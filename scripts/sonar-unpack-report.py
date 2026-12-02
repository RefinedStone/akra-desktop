"""Extract exactly one bounded report and its manifest; never trust zip paths."""
import pathlib
import stat
import sys
import zipfile

MAX_MANIFEST = 128 * 1024
MAX_REPORT = 64 * 1024 * 1024

def unpack(archive, output, report):
    if report not in ("report.jsonl", "report.lcov"):
        raise ValueError("unsupported report filename")
    expected = {"manifest.json": MAX_MANIFEST, report: MAX_REPORT}
    with zipfile.ZipFile(archive) as zipped:
        infos = zipped.infolist()
        if len(infos) != 2 or {entry.filename for entry in infos} != expected.keys():
            raise ValueError("unexpected or duplicate archive entries")
        for entry in infos:
            mode = entry.external_attr >> 16
            if entry.is_dir() or stat.S_IFMT(mode) not in (0, stat.S_IFREG) or entry.flag_bits & 1:
                raise ValueError("non-regular/encrypted archive entry")
            limit = expected[entry.filename]
            if entry.file_size > limit:
                raise ValueError("oversized archive entry")
            with zipped.open(entry) as source:
                data = source.read(limit + 1)
                if len(data) != entry.file_size or len(data) > limit:
                    raise ValueError("archive entry length mismatch")
            with (pathlib.Path(output) / entry.filename).open("xb") as target:
                target.write(data)

if __name__ == "__main__":
    unpack(*sys.argv[1:])
