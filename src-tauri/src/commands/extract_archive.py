"""Extract regular archive members into an empty, private staging directory."""

import pathlib
import shutil
import stat
import sys
import tarfile
import zipfile


archive, target = sys.argv[1:]
root = pathlib.Path(target)


def destination(name):
    path = pathlib.PurePosixPath(name)
    if path.is_absolute() or ".." in path.parts:
        raise ValueError(f"Archive member leaves the destination: {name!r}")
    return root.joinpath(*path.parts)


def write_file(path, source, executable=False):
    path.parent.mkdir(parents=True, exist_ok=True)
    with source, path.open("xb") as output:
        shutil.copyfileobj(source, output)
    if executable:
        path.chmod(path.stat().st_mode | stat.S_IXUSR)


try:
    if zipfile.is_zipfile(archive):
        with zipfile.ZipFile(archive) as source:
            for member in source.infolist():
                output = destination(member.filename)
                mode = member.external_attr >> 16
                if stat.S_IFMT(mode) not in (0, stat.S_IFREG, stat.S_IFDIR):
                    raise ValueError(f"Unsupported archive member: {member.filename!r}")
                if member.is_dir():
                    output.mkdir(parents=True, exist_ok=True)
                else:
                    write_file(output, source.open(member), bool(mode & stat.S_IXUSR))
    else:
        with tarfile.open(archive, "r:*") as source:
            for member in source:
                output = destination(member.name)
                if member.isdir():
                    output.mkdir(parents=True, exist_ok=True)
                elif member.isfile():
                    write_file(output, source.extractfile(member), bool(member.mode & stat.S_IXUSR))
                else:
                    raise ValueError(f"Unsupported archive member: {member.name!r}")
except (OSError, ValueError, RuntimeError, tarfile.TarError, zipfile.BadZipFile) as error:
    sys.exit(str(error))
