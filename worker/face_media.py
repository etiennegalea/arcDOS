"""Bounded document-image and video-frame decoding in a disposable child process."""

import base64
import io
import json
import math
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import zipfile

from .image_embeddings import UnsupportedImage, load_image


MAX_FRAMES = 32
MAX_FRAME_BYTES = 192 * 1024
MAX_OUTPUT_BYTES = 9 * 1024 * 1024
DECODE_TIMEOUT = 45
VIDEO_FORMATS = {
    "mp4": "mov", "m4v": "mov", "mov": "mov", "webm": "matroska", "mkv": "matroska",
    "avi": "avi", "ogv": "ogg", "mpeg": "mpeg", "mpg": "mpeg", "ts": "mpegts",
}
OFFICE_PREFIXES = {
    "docx": ("word/document.xml", "word/media/"),
    "xlsx": ("xl/workbook.xml", "xl/media/"),
    "pptx": ("ppt/presentation.xml", "ppt/media/"),
    "odt": ("mimetype", "Pictures/"), "ods": ("mimetype", "Pictures/"),
    "odp": ("mimetype", "Pictures/"),
}
DOCUMENT_FORMATS = {"pdf", *OFFICE_PREFIXES}
HEIF_FORMATS = {"heic", "heif"}


def file_limit() -> int:
    value = int(os.environ.get("ARCDOS_AI_FACE_MAX_FILE_MB", "100"))
    if not 1 <= value <= 256:
        raise ValueError("ARCDOS_AI_FACE_MAX_FILE_MB must be between 1 and 256")
    return value * 1_000_000


def frame(data, label):
    return jpeg_frame(load_image(data, 1024, square=False), label)


def jpeg_frame(image, label):
    output = io.BytesIO()
    image.save(output, "JPEG", quality=80)
    if output.tell() > MAX_FRAME_BYTES:
        output = io.BytesIO()
        image.save(output, "JPEG", quality=55)
    if output.tell() > MAX_FRAME_BYTES:
        raise UnsupportedImage("decoded image exceeds the frame budget")
    return {"image": base64.b64encode(output.getvalue()).decode("ascii"), "source_label": label}


def office_frames(data, kind):
    required, prefix = OFFICE_PREFIXES[kind]
    output = []
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        members = archive.infolist()
        if len(members) > 4096 or required not in archive.namelist():
            raise UnsupportedImage("invalid document archive")
        expanded = 0
        for item in sorted(members, key=lambda member: member.filename):
            if not item.filename.startswith(prefix) or item.is_dir():
                continue
            if Path(item.filename).suffix.lower() not in {".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".tif", ".tiff", ".avif"}:
                continue
            expanded += item.file_size
            if item.flag_bits & 1 or item.file_size > 16 * 1024 * 1024 or expanded > 64 * 1024 * 1024:
                raise UnsupportedImage("document image expansion limit exceeded")
            with archive.open(item) as source:
                image = source.read(16 * 1024 * 1024 + 1)
            if len(image) != item.file_size:
                raise UnsupportedImage("invalid embedded image size")
            output.append(frame(image, f"Image {len(output) + 1}"))
            if len(output) == MAX_FRAMES:
                break
    return output


def pdf_frames(data):
    from pypdf import PdfReader, apply_configuration

    with apply_configuration(
        maximum_declared_stream_length=16 * 1024 * 1024,
        array_based_stream_maximum_output_length=16 * 1024 * 1024,
        zlib_maximum_output_length=16 * 1024 * 1024,
        lzw_maximum_output_length=16 * 1024 * 1024,
        run_length_maximum_output_length=16 * 1024 * 1024,
        jbig2_maximum_output_length=16 * 1024 * 1024,
        image_maximum_buffer_size=64 * 1024 * 1024,
        stream_decoding_work_maximum_length=64 * 1024 * 1024,
        page_tree_maximum_entries=1024, page_tree_maximum_page_entries=4096,
        jbig2dec_binary=None,
    ):
        reader = PdfReader(io.BytesIO(data), strict=True)
        if reader.is_encrypted or len(reader.pages) > 256:
            raise UnsupportedImage("encrypted PDF or page limit exceeded")
        output = []
        total = 0
        for page_number, page in enumerate(reader.pages, 1):
            for image in page.images:
                total += len(image.data)
                if total > 64 * 1024 * 1024 or len(image.data) > 16 * 1024 * 1024:
                    raise UnsupportedImage("PDF image limit exceeded")
                output.append(frame(image.data, f"Page {page_number}, image {len(output) + 1}"))
                if len(output) == MAX_FRAMES:
                    return output
        return output


def video_frames(data, kind):
    with tempfile.TemporaryDirectory(prefix="arcdos-face-video-") as temporary:
        source = Path(temporary) / f"source.{kind}"
        source.write_bytes(data)
        input_options = ["-protocol_whitelist", "file,pipe", "-f", VIDEO_FORMATS[kind]]
        if VIDEO_FORMATS[kind] == "mov":
            input_options.extend(["-enable_drefs", "0"])
        probe = subprocess.run(
            ["ffprobe", "-v", "error", *input_options, "-select_streams", "v:0",
             "-show_entries", "stream=width,height:format=duration", "-of", "json", str(source)],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=5, check=True,
        )
        if len(probe.stdout) > 16384:
            raise UnsupportedImage("invalid video metadata")
        metadata = json.loads(probe.stdout)
        streams = metadata.get("streams", [])
        if not streams or not 1 <= int(streams[0]["width"]) * int(streams[0]["height"]) <= 16_000_000:
            raise UnsupportedImage("video dimensions exceed the pixel budget")
        duration = float(metadata.get("format", {}).get("duration", 0))
        if not math.isfinite(duration) or not 0 <= duration <= 86400:
            raise UnsupportedImage("invalid video duration")
        count = min(16, max(1, math.ceil(duration / 10)))
        output = []
        for index in range(count):
            timestamp = duration * index / count
            decoded = subprocess.run(
                ["ffmpeg", "-nostdin", "-v", "error", "-threads", "1", "-filter_threads", "1",
                 *input_options, "-ss", str(timestamp), "-i", str(source), "-map", "0:v:0",
                 "-an", "-sn", "-dn", "-frames:v", "1", "-vf",
                 "scale=1024:1024:force_original_aspect_ratio=decrease", "-threads", "1",
                 "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1"],
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=8, check=True,
            )
            if decoded.stdout:
                seconds = int(timestamp)
                output.append(frame(decoded.stdout, f"Video {seconds // 3600:02}:{seconds // 60 % 60:02}:{seconds % 60:02}"))
        return output


def decode(data, kind):
    if not data or len(data) >= file_limit():
        raise UnsupportedImage("file size limit exceeded")
    if kind == "pdf":
        return pdf_frames(data)
    if kind in OFFICE_PREFIXES:
        return office_frames(data, kind)
    if kind in VIDEO_FORMATS:
        return video_frames(data, kind)
    if kind in HEIF_FORMATS:
        from PIL import Image, ImageOps
        from pillow_heif import register_heif_opener

        register_heif_opener(decode_threads=1, thumbnails=False, depth_images=False, aux_images=False)
        with Image.open(io.BytesIO(data), formats=["HEIF"]) as source:
            if source.width * source.height > 50_000_000:
                raise UnsupportedImage("HEIF image exceeds the pixel limit")
            ImageOps.exif_transpose(source, in_place=True)
            source.thumbnail((1024, 1024), Image.Resampling.BICUBIC)
            return [jpeg_frame(source.convert("RGB"), "")]
    raise UnsupportedImage("unsupported face input format")


def run_frames(data, kind, timeout=DECODE_TIMEOUT, command=None):
    """Keep document, video, and HEIF decoders out of the model-serving process."""
    command = command or [sys.executable, "-B", "-m", "worker.face_media", kind]
    with tempfile.TemporaryDirectory(prefix="arcdos-face-decode-") as temporary:
        return _run_child(data, command, timeout, temporary)


def _run_child(data, command, timeout, temporary):
    child = subprocess.Popen(
        command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        start_new_session=True, env={**os.environ, "TMPDIR": temporary},
    )
    try:
        output, _ = child.communicate(input=data, timeout=timeout)
    except subprocess.TimeoutExpired as error:
        os.killpg(child.pid, signal.SIGKILL)
        child.communicate()
        raise UnsupportedImage("document/video decoding timed out") from error
    if child.returncode or len(output) > MAX_OUTPUT_BYTES:
        raise UnsupportedImage("invalid document/video or decoding budget exceeded")
    frames = json.loads(output)
    if not isinstance(frames, list) or len(frames) > MAX_FRAMES:
        raise UnsupportedImage("invalid decoded frames")
    decoded = []
    for item in frames:
        label = item["source_label"]
        image = base64.b64decode(item["image"], validate=True)
        if len(image) > MAX_FRAME_BYTES or not isinstance(label, str) or len(label) > 128:
            raise UnsupportedImage("decoded frame limit exceeded")
        decoded.append((image, label))
    return decoded


def embed_media(data, kind, encoder, detect_animals=None):
    output = []
    frames = run_frames(data, kind)
    deadline = time.monotonic() + 30
    for image, label in frames:
        if time.monotonic() >= deadline:
            break
        if detect_animals is not None:
            detect_animals(image, label)
        if len(output) == 16:
            continue
        previous_frames = output.copy()
        for face in encoder.embed_faces(image):
            # Keep one representative when the same person recurs across pages/frames.
            if any(sum(a * b for a, b in zip(face["vector"], previous["vector"])) >= 0.70 for previous in previous_frames):
                continue
            face["source_label"] = label
            output.append(face)
            if len(output) == 16:
                if detect_animals is None:
                    return output
                break
    return output


def main():
    import resource

    resource.setrlimit(resource.RLIMIT_AS, (768 * 1024 * 1024,) * 2)
    resource.setrlimit(resource.RLIMIT_CPU, (35, 35))
    resource.setrlimit(resource.RLIMIT_FSIZE, (256 * 1_000_000,) * 2)
    resource.setrlimit(resource.RLIMIT_NOFILE, (64, 64))
    data = sys.stdin.buffer.read(file_limit())
    result = json.dumps(decode(data, sys.argv[1]), separators=(",", ":")).encode("utf-8")
    if len(result) > MAX_OUTPUT_BYTES:
        raise UnsupportedImage("decoded frame response too large")
    sys.stdout.buffer.write(result)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        sys.exit(2)
