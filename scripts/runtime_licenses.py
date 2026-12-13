import importlib.metadata
from pathlib import Path
import shutil
import sys
import sysconfig

target = Path(sys.argv[1])
for distribution in importlib.metadata.distributions():
    name = distribution.metadata["Name"]
    directory = target / name
    for entry in distribution.files or []:
        if Path(entry).name.upper().startswith(("COPYING", "LICENSE", "NOTICE")):
            source = Path(distribution.locate_file(entry))
            if source.is_file():
                directory.mkdir(exist_ok=True)
                shutil.copyfile(source, directory / Path(entry).name)
python = Path(sysconfig.get_path("stdlib")).parent.parent / "LICENSE"
if python.is_file():
    shutil.copyfile(python, target / "CPython.txt")
