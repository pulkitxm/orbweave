import os
import subprocess
import sys

from . import __version__
from ._binary import InstallError, ensure_binary, release_version


def main(argv=None):
    args = list(sys.argv[1:] if argv is None else argv)
    try:
        binary = ensure_binary(release_version(__version__), log=lambda line: print(line, file=sys.stderr))
    except InstallError as e:
        print("orbweave: %s" % e, file=sys.stderr)
        print("orbweave: other ways to install: https://orbweave.pulkit.page/docs/install/", file=sys.stderr)
        return 1
    if sys.platform == "win32":
        try:
            return subprocess.call([str(binary)] + args)
        except KeyboardInterrupt:
            return 130
    os.execv(str(binary), [str(binary)] + args)
    return 1


if __name__ == "__main__":
    sys.exit(main())
