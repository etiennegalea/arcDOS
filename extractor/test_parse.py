"""Synthetic format fixtures and parser bounds; no personal documents are used."""

import io
import struct
import unittest
import warnings
import zipfile
from unittest.mock import patch

from docx import Document
from openpyxl import Workbook
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from .parse import ExtractionError, Passages, encode_result, extract


def pdf_fixture(text="Synthetic lunar archive", encrypted=False, pages=1):
    writer = PdfWriter()
    for _ in range(pages):
        page = writer.add_blank_page(width=400, height=400)
        font = DictionaryObject({NameObject("/Type"): NameObject("/Font"), NameObject("/Subtype"): NameObject("/Type1"), NameObject("/BaseFont"): NameObject("/Helvetica")})
        page[NameObject("/Resources")] = DictionaryObject({NameObject("/Font"): DictionaryObject({NameObject("/F1"): font})})
        if text:
            stream = DecodedStreamObject()
            stream.set_data(b"BT /F1 12 Tf 20 300 Td (" + text.encode("ascii") + b") Tj ET")
            page[NameObject("/Contents")] = writer._add_object(stream)
    if encrypted:
        writer.encrypt("synthetic-password")
    output = io.BytesIO()
    writer.write(output)
    return output.getvalue()


def docx_fixture():
    document = Document()
    document.add_paragraph("Synthetic Saturn launch dossier")
    table = document.add_table(rows=2, cols=2)
    table.cell(0, 0).text = "Project"
    table.cell(0, 1).text = "Owner"
    table.cell(1, 0).text = "Titan"
    table.cell(1, 1).text = "Research"
    document.add_paragraph("Final rendezvous notes")
    output = io.BytesIO()
    document.save(output)
    return output.getvalue()


def xlsx_fixture():
    workbook = Workbook()
    sheet = workbook.active
    sheet.title = "Missions"
    sheet.append(["Project", "Budget", "Status"])
    sheet.append(["Neptune", 24000, "Approved"])
    sheet.append(["Jupiter", "=SUM(1,2)", "Pending"])
    output = io.BytesIO()
    workbook.save(output)
    workbook.close()
    return output.getvalue()


def rewrite_zip(data, extra=None, replace=None):
    output = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(data)) as original, zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as changed:
        for member in original.infolist():
            body = original.read(member.filename)
            if replace and member.filename in replace:
                body = replace[member.filename]
            changed.writestr(member.filename, body)
        for name, body in (extra or {}).items():
            changed.writestr(name, body)
    return output.getvalue()


class ParseTests(unittest.TestCase):
    def test_pdf_text_location_and_blank(self):
        passages = extract("pdf", pdf_fixture())["passages"]
        self.assertIn("lunar archive", passages[0]["text"])
        self.assertEqual("page:1", passages[0]["location"])
        self.assertEqual([], extract("pdf", pdf_fixture(text=""))["passages"])

    def test_docx_preserves_paragraph_and_table_order(self):
        passages = extract("docx", docx_fixture())["passages"]
        self.assertEqual(["paragraph:1", "table:1/row:1", "table:1/row:2", "paragraph:2"], [p["location"] for p in passages])
        self.assertIn("Titan | Research", passages[2]["text"])

    def test_xlsx_row_headers_locations_and_no_formula_evaluation(self):
        passages = extract("xlsx", xlsx_fixture())["passages"]
        self.assertIn("Project: Neptune", passages[1]["text"])
        self.assertIn("Budget: 24000", passages[1]["text"])
        self.assertEqual("sheet:Missions!A2:C2", passages[1]["location"])
        self.assertNotIn("SUM", str(passages))
        self.assertNotIn("Budget:", passages[2]["text"])

    def test_blank_office_files(self):
        document = Document()
        document.add_table(rows=2, cols=2)
        output = io.BytesIO()
        document.save(output)
        self.assertEqual([], extract("docx", output.getvalue())["passages"])
        workbook = Workbook()
        output = io.BytesIO()
        workbook.save(output)
        workbook.close()
        self.assertEqual([], extract("xlsx", output.getvalue())["passages"])

    def test_encrypted_wrong_kind_and_malformed_rejected(self):
        for kind, body in [("pdf", pdf_fixture(encrypted=True)), ("pdf", b"%PDF-1.7\nmalformed"), ("docx", b"PK broken"), ("xlsx", docx_fixture()), ("xls", b"old Excel"), ("pdf", b"")]:
            with self.subTest(kind=kind, size=len(body)), self.assertRaises(ExtractionError):
                extract(kind, body)

    def test_archive_paths_duplicates_compression_ratio_and_entities_rejected(self):
        document = docx_fixture()
        malicious = [
            rewrite_zip(document, extra={"../escape.xml": b"<x/>"}),
            rewrite_zip(document, extra={"/absolute.xml": b"<x/>"}),
            rewrite_zip(document, extra={"word\\escape.xml": b"<x/>"}),
            rewrite_zip(document, extra={"word/../escape.xml": b"<x/>"}),
            rewrite_zip(document, extra={"word/bomb.bin": b"x" * (1024 * 1024)}),
            rewrite_zip(document, replace={"word/document.xml": b'<!DOCTYPE x [<!ENTITY x "EXPAND">]><x>&x;</x>'}),
        ]
        with zipfile.ZipFile(io.BytesIO(document)) as archive, warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            duplicate = rewrite_zip(document, extra={"word/document.xml": archive.read("word/document.xml")})
        malicious.append(duplicate)
        for body in malicious:
            with self.subTest(size=len(body)), self.assertRaises(ExtractionError):
                extract("docx", body)

    def test_encrypted_archive_and_pdf_decompression_limit(self):
        document = bytearray(docx_fixture())
        # Encryption flags are rejected before attempting to interpret the member.
        first_central = document.index(b"PK\x01\x02")
        flags = struct.unpack_from("<H", document, first_central + 8)[0]
        struct.pack_into("<H", document, first_central + 8, flags | 1)
        with self.assertRaises(ExtractionError):
            extract("docx", bytes(document))

        writer = PdfWriter()
        page = writer.add_blank_page(width=400, height=400)
        stream = DecodedStreamObject()
        stream.set_data(b" " * 4096)
        page[NameObject("/Contents")] = writer._add_object(stream.flate_encode())
        output = io.BytesIO()
        writer.write(output)
        with patch("extractor.parse.MAX_PDF_STREAM_BYTES", 1024), self.assertRaises(ExtractionError):
            extract("pdf", output.getvalue())

    def test_archive_size_member_and_xml_budgets(self):
        for constant, value in [("MAX_ZIP_MEMBERS", 2), ("MAX_ZIP_MEMBER_BYTES", 100), ("MAX_ZIP_EXPANDED_BYTES", 1000), ("MAX_XML_ELEMENTS", 2)]:
            with self.subTest(constant=constant), patch("extractor.parse." + constant, value), self.assertRaises(ExtractionError):
                extract("docx", docx_fixture())

    def test_text_count_and_response_budgets(self):
        with patch("extractor.parse.MAX_TEXT_BYTES", 3), self.assertRaises(ExtractionError):
            Passages().add("éé", "paragraph:1")
        passages = Passages()
        passages.add("one", "paragraph:1")
        with patch("extractor.parse.MAX_TEXT_BYTES", 6), self.assertRaises(ExtractionError):
            passages.add("two", "paragraph:2")
        with patch("extractor.parse.MAX_PASSAGES", 1), self.assertRaises(ExtractionError):
            passages.add("two", "paragraph:2")
        with patch("extractor.parse.MAX_RESPONSE_BYTES", 4), self.assertRaises(ExtractionError):
            encode_result({"version": "extract-v1", "passages": []})
        with patch("extractor.parse.MAX_INPUT_BYTES", 1), self.assertRaises(ExtractionError):
            extract("pdf", pdf_fixture())

    def test_pdf_page_and_decoded_stream_budgets(self):
        with patch("extractor.parse.MAX_PDF_PAGES", 1), self.assertRaises(ExtractionError):
            extract("pdf", pdf_fixture(pages=2))
        with patch("extractor.parse.MAX_PDF_DECODED_BYTES", 1), self.assertRaises(ExtractionError):
            extract("pdf", pdf_fixture())
        with patch("extractor.parse.MAX_PDF_STREAM_BYTES", 16), self.assertRaises(ExtractionError):
            extract("pdf", pdf_fixture())

    def test_xlsx_limits_and_incorrect_small_dimensions(self):
        body = xlsx_fixture()
        with patch("extractor.parse.MAX_COLUMNS", 2), self.assertRaises(ExtractionError):
            extract("xlsx", body)
        with patch("extractor.parse.MAX_CELLS", 2), self.assertRaises(ExtractionError):
            extract("xlsx", body)
        with zipfile.ZipFile(io.BytesIO(body)) as archive:
            xml = archive.read("xl/worksheets/sheet1.xml").replace(b'dimension ref="A1:C3"', b'dimension ref="A1:A1"')
        changed = rewrite_zip(body, replace={"xl/worksheets/sheet1.xml": xml})
        self.assertIn("Neptune", str(extract("xlsx", changed)))

    def test_external_relationship_is_not_followed(self):
        body = docx_fixture()
        with zipfile.ZipFile(io.BytesIO(body)) as archive:
            rels = archive.read("word/_rels/document.xml.rels").replace(b"</Relationships>", b'<Relationship Id="rId999" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="http://127.0.0.1:1/private" TargetMode="External"/></Relationships>')
        changed = rewrite_zip(body, replace={"word/_rels/document.xml.rels": rels})
        self.assertIn("Saturn", str(extract("docx", changed)))


if __name__ == "__main__":
    unittest.main()
