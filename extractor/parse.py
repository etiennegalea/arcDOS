"""One disposable parse per process. Inputs and outputs never use shared storage."""

import contextlib
import io
import json
import logging
import stat
import sys
import zipfile
from datetime import date, datetime, time
from pathlib import PurePosixPath

VERSION = "extract-v1"
KINDS = {"pdf", "docx", "xlsx"}
MAX_INPUT_BYTES = 16 * 1024 * 1024
MAX_TEXT_BYTES = 256 * 1024
MAX_PASSAGES = 4096
MAX_RESPONSE_BYTES = 1024 * 1024
MAX_LOCATION_BYTES = 256
MAX_ZIP_MEMBERS = 2048
MAX_ZIP_MEMBER_BYTES = 16 * 1024 * 1024
MAX_ZIP_EXPANDED_BYTES = 64 * 1024 * 1024
MAX_ZIP_RATIO = 250
MAX_XML_ELEMENTS = 500_000
MAX_PDF_PAGES = 256
MAX_PDF_STREAM_BYTES = 4 * 1024 * 1024
MAX_PDF_DECODED_BYTES = 32 * 1024 * 1024
MAX_SHEETS = 32
MAX_ROWS = 10_000
MAX_COLUMNS = 256
MAX_CELLS = 100_000


class ExtractionError(Exception):
    """The document cannot be processed within the supported format bounds."""


class Passages:
    def __init__(self):
        self.items = []
        self.text_bytes = 0

    def add(self, text: str, location: str):
        text = "\n".join(" ".join(line.split()) for line in text.splitlines()).strip()
        text = "".join(c for c in text if c in "\n\t" or ord(c) >= 32)
        if not text:
            return
        size = len(text.encode("utf-8")) + (1 if self.items else 0)
        if (
            self.text_bytes + size > MAX_TEXT_BYTES
            or len(self.items) >= MAX_PASSAGES
            or len(location.encode("utf-8")) > MAX_LOCATION_BYTES
            or any(ord(c) < 32 or 127 <= ord(c) <= 159 for c in location)
        ):
            raise ExtractionError("document text limit exceeded")
        self.text_bytes += size
        self.items.append({"text": text, "location": location})

    def result(self) -> dict:
        result = {"version": VERSION, "passages": self.items}
        encode_result(result)
        return result


def encode_result(result: dict) -> bytes:
    body = json.dumps(result, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode("utf-8")
    if len(body) > MAX_RESPONSE_BYTES:
        raise ExtractionError("document response limit exceeded")
    return body


def validate_archive(data: bytes, kind: str):
    """Check actual expansion and XML before a library sees the package.

    Nothing is extracted to disk. External relationships are never fetched; DTDs,
    entities, unsafe paths, duplicate names, and encrypted members are rejected.
    """
    from defusedxml.ElementTree import iterparse

    expected = "word/document.xml" if kind == "docx" else "xl/workbook.xml"
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        members = archive.infolist()
        if len(members) > MAX_ZIP_MEMBERS:
            raise ExtractionError("archive member limit exceeded")
        names = set()
        expanded = 0
        for member in members:
            name = member.filename
            path = PurePosixPath(name)
            if (
                not name
                or "\\" in name
                or "\0" in name
                or ":" in name
                or path.is_absolute()
                or any(part in {".", ".."} for part in name.split("/"))
                or name in names
                or stat.S_ISLNK(member.external_attr >> 16)
                or member.flag_bits & 1
                or member.compress_type not in {zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED}
            ):
                raise ExtractionError("unsafe or encrypted archive")
            names.add(name)
            expanded += member.file_size
            if (
                member.file_size > MAX_ZIP_MEMBER_BYTES
                or expanded > MAX_ZIP_EXPANDED_BYTES
                or member.file_size > max(1, member.compress_size) * MAX_ZIP_RATIO
            ):
                raise ExtractionError("archive expansion limit exceeded")
            actual = 0
            with archive.open(member) as content:
                while chunk := content.read(64 * 1024):
                    actual += len(chunk)
                    if actual > MAX_ZIP_MEMBER_BYTES or actual > member.file_size:
                        raise ExtractionError("archive expansion limit exceeded")
            if actual != member.file_size:
                raise ExtractionError("invalid archive size")
            if name.endswith((".xml", ".rels")):
                count = 0
                with archive.open(member) as content:
                    for _, element in iterparse(
                        content, events=("end",), forbid_dtd=True,
                        forbid_entities=True, forbid_external=True,
                    ):
                        count += 1
                        if count > MAX_XML_ELEMENTS:
                            raise ExtractionError("XML element limit exceeded")
                        element.clear()
        if expected not in names or "[Content_Types].xml" not in names:
            raise ExtractionError("document format does not match request")


def extract_pdf(data: bytes, passages: Passages):
    from pypdf import PdfReader, apply_configuration

    if not data.startswith(b"%PDF-"):
        raise ExtractionError("invalid PDF header")
    with apply_configuration(
        maximum_declared_stream_length=MAX_PDF_STREAM_BYTES,
        array_based_stream_maximum_output_length=MAX_PDF_STREAM_BYTES,
        zlib_maximum_output_length=MAX_PDF_STREAM_BYTES,
        lzw_maximum_output_length=MAX_PDF_STREAM_BYTES,
        run_length_maximum_output_length=MAX_PDF_STREAM_BYTES,
        brotli_maximum_output_length=MAX_PDF_STREAM_BYTES,
        jbig2_maximum_output_length=MAX_PDF_STREAM_BYTES,
        image_maximum_buffer_size=MAX_PDF_STREAM_BYTES,
        stream_decoding_work_maximum_length=MAX_PDF_STREAM_BYTES * 4,
        stream_parsing_work_maximum_count=500_000,
        page_tree_maximum_entries=MAX_PDF_PAGES * 4,
        page_tree_maximum_page_entries=MAX_PDF_PAGES * 1024,
        xform_maximum_invocations_per_extraction=256,
        jbig2dec_binary=None,
    ):
        reader = PdfReader(io.BytesIO(data), strict=True)
        if reader.is_encrypted:
            raise ExtractionError("encrypted documents are unsupported")
        if len(reader.pages) > MAX_PDF_PAGES:
            raise ExtractionError("PDF page limit exceeded")
        decoded = 0
        for index, page in enumerate(reader.pages, 1):
            contents = page.get_contents()
            size = len(contents.get_data()) if contents is not None else 0
            decoded += size
            if size > MAX_PDF_STREAM_BYTES or decoded > MAX_PDF_DECODED_BYTES:
                raise ExtractionError("PDF stream limit exceeded")
            # Embedded files, annotations, images, JavaScript and actions are ignored.
            passages.add(page.extract_text() or "", f"page:{index}")


def extract_docx(data: bytes, passages: Passages):
    from docx import Document
    from docx.table import Table
    from docx.text.paragraph import Paragraph

    validate_archive(data, "docx")
    document = Document(io.BytesIO(data))
    paragraph = 0
    table = 0
    for block in document.iter_inner_content():
        if isinstance(block, Paragraph):
            paragraph += 1
            passages.add(block.text, f"paragraph:{paragraph}")
        elif isinstance(block, Table):
            table += 1
            for row_number, row in enumerate(block.rows, 1):
                cells = []
                seen = set()
                for cell in row.cells:
                    if cell._tc not in seen:
                        cells.append(cell.text)
                        seen.add(cell._tc)
                if any(cell.strip() for cell in cells):
                    passages.add(" | ".join(cells), f"table:{table}/row:{row_number}")


def cell_text(value) -> str:
    if value is None:
        return ""
    if isinstance(value, (datetime, date, time)):
        return value.isoformat()
    return str(value)


def extract_xlsx(data: bytes, passages: Passages):
    from openpyxl import load_workbook
    from openpyxl.utils.cell import get_column_letter

    validate_archive(data, "xlsx")
    workbook = load_workbook(
        io.BytesIO(data), read_only=True, data_only=True, keep_links=False, keep_vba=False,
    )
    try:
        if len(workbook.worksheets) > MAX_SHEETS:
            raise ExtractionError("worksheet limit exceeded")
        visited_cells = 0
        for sheet in workbook.worksheets:
            if (sheet.max_row or 0) > MAX_ROWS or (sheet.max_column or 0) > MAX_COLUMNS:
                raise ExtractionError("worksheet dimensions limit exceeded")
            sheet.reset_dimensions()
            headers = None
            for row_number, row in enumerate(sheet.iter_rows(), 1):
                visited_cells += len(row)
                if row_number > MAX_ROWS or len(row) > MAX_COLUMNS or visited_cells > MAX_CELLS:
                    raise ExtractionError("worksheet cell limit exceeded")
                values = [(i, cell_text(cell.value)) for i, cell in enumerate(row, 1) if cell.value is not None]
                values = [(i, value) for i, value in values if value.strip()]
                if not values:
                    continue
                start = get_column_letter(values[0][0])
                end = get_column_letter(values[-1][0])
                location = f"sheet:{sheet.title}!{start}{row_number}:{end}{row_number}"
                if headers is None:
                    headers = dict(values)
                    text = " | ".join(f"{get_column_letter(i)}: {value}" for i, value in values)
                else:
                    text = " | ".join(f"{headers.get(i, get_column_letter(i))}: {value}" for i, value in values)
                passages.add(f"Sheet: {sheet.title}\n{text}", location)
    finally:
        workbook.close()


def extract(kind: str, data: bytes) -> dict:
    if kind not in KINDS or not data or len(data) > MAX_INPUT_BYTES:
        raise ExtractionError("unsupported or oversized document")
    passages = Passages()
    try:
        {"pdf": extract_pdf, "docx": extract_docx, "xlsx": extract_xlsx}[kind](data, passages)
        return passages.result()
    except (ExtractionError, ImportError):
        raise
    except Exception as error:
        # Never return parser errors that could contain private document contents.
        raise ExtractionError("malformed or unsupported document") from error


def constrain_process():
    if sys.platform != "linux":
        return
    import resource

    for kind, value in (
        (resource.RLIMIT_AS, 512 * 1024 * 1024),
        (resource.RLIMIT_CPU, 10),
        (resource.RLIMIT_FSIZE, 0),
        (resource.RLIMIT_CORE, 0),
        (resource.RLIMIT_NOFILE, 32),
    ):
        resource.setrlimit(kind, (value, value))


def main():
    logging.disable(logging.CRITICAL)
    try:
        constrain_process()
        data = sys.stdin.buffer.read(MAX_INPUT_BYTES + 1)
        with contextlib.redirect_stdout(sys.stderr):
            result = extract(sys.argv[1] if len(sys.argv) == 2 else "", data)
        sys.stdout.buffer.write(encode_result(result))
    except ImportError:
        return 3
    except Exception:
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
