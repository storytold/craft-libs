"""The one check on a path named on a script's command line, in a module that does nothing on import."""
import os

def local_path(path):
    """`path` resolved, which must name a place inside the working directory: the scripts read and write only there."""
    base = os.path.realpath(os.getcwd())
    full = os.path.realpath(path)
    if os.path.commonpath([base, full]) != base: raise SystemExit('%s is outside the working directory %s' % (path, base))
    return full
