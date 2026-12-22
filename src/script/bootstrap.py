# Started by TECTA: runs the editor's text under the script's own name, and
# reports the line of an error.
import json
import linecache
import os
import sys
import traceback
import types


def run():
    source_path, name, report = sys.argv[1:4]
    with open(source_path, encoding="utf-8") as file:
        source = file.read()
    # Tracebacks quote the text that runs, not what the file on disk holds.
    linecache.cache[name] = (len(source), None, source.splitlines(True), name)
    sys.argv[:] = [name]
    if os.path.isabs(name):
        # A saved script may import its neighbours, after tecta itself.
        sys.path.insert(1, os.path.dirname(name))
    module = types.ModuleType("__main__")
    module.__file__ = name
    sys.modules["__main__"] = module
    try:
        exec(compile(source, name, "exec"), module.__dict__)
    except SystemExit:
        raise
    except BaseException as error:
        line = None
        if isinstance(error, SyntaxError) and error.filename == name:
            line = error.lineno
        else:
            frame = error.__traceback__
            while frame:
                if frame.tb_frame.f_code.co_filename == name:
                    line = frame.tb_lineno
                frame = frame.tb_next
        sys.stdout.flush()
        traceback.print_exception(type(error), error, error.__traceback__.tb_next)
        sys.stderr.flush()
        message = traceback.format_exception_only(type(error), error)[-1].strip()
        with open(report, "w", encoding="utf-8") as file:
            json.dump({"line": line, "message": message[:600]}, file)
        sys.exit(1)


run()
