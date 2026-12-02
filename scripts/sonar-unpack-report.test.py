import importlib.util
import pathlib
import os
import subprocess
import sys
import stat
import tempfile
import unittest
import warnings
import zipfile

module_path = pathlib.Path(__file__).with_name("sonar-unpack-report.py")
spec = importlib.util.spec_from_file_location("unpack", module_path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

class UnpackTests(unittest.TestCase):
    def exercise(self, entries, success):
        with tempfile.TemporaryDirectory() as temp:
            base = pathlib.Path(temp)
            archive, output = base / "test.zip", base / "out"
            output.mkdir()
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as z:
                    for key, data in entries:
                        z.writestr(key, data)
            if success:
                module.unpack(archive, output, "report.lcov")
                self.assertEqual((output / "report.lcov").read_bytes(), b"report")
            else:
                with self.assertRaises(ValueError):
                    module.unpack(archive, output, "report.lcov")
    def test_valid(self):
        self.exercise([("manifest.json",b"{}"),("report.lcov",b"report")],True)
    def test_invalid(self):
        symlink=zipfile.ZipInfo("report.lcov")
        symlink.create_system=3
        symlink.external_attr=(stat.S_IFLNK|0o777)<<16
        for entries in [
            [("manifest.json",b"{}"),("../report.lcov",b"x")],
            [("manifest.json",b"{}"),("report.lcov",b"x"),("report.lcov",b"y")],
            [("manifest.json",b"x"*(128*1024+1)),("report.lcov",b"x")],
            [("manifest.json",b"{}"),(symlink,b"/etc/passwd")]
        ]: self.exercise(entries,False)

    def test_cli_fixed_kind(self):
        with tempfile.TemporaryDirectory() as temp:
            base = pathlib.Path(temp)
            directory = base / "akra-sonar-import" / "ts-lcov"
            directory.mkdir(parents=True)
            with zipfile.ZipFile(directory / "archive.zip", "w") as z:
                z.writestr("manifest.json", b"{}")
                z.writestr("report.lcov", b"report")
            env = dict(os.environ, RUNNER_TEMP=temp)
            rejected = subprocess.run([sys.executable, str(module_path), "../outside"], env=env, capture_output=True)
            self.assertNotEqual(rejected.returncode, 0)
            valid = subprocess.run([sys.executable, str(module_path), "ts-lcov"], env=env, capture_output=True)
            self.assertEqual(valid.returncode, 0, valid.stderr)
            self.assertEqual((directory / "report.lcov").read_bytes(), b"report")

if __name__=="__main__":
    unittest.main()
