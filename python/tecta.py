"""Call TECTA's commands from Python. Standard library only.

    import tecta

    wall = tecta.wall.create(start=[0, 0], end=[6, 0])
    tecta.opening.create(wall=wall["id"], at=2.0, width=1.2, height=1.5, sill=0.8)
    for obj in tecta.object.list(type="wall")["objects"]:
        print(obj["id"], obj["name"])

Every command of docs/commands.md is available under its own name, with its
parameters as keyword arguments; `tecta.call("wall.create", ...)` is the same
thing. A command that fails raises `tecta.Error` and changes nothing. Where a
parameter is a Python keyword, add an underscore: `from_="autosave"`.

Run from TECTA's script editor, the whole run is one undo step. Run from
outside, TECTA must be open with TECTA menu > AI connection on, and each
command is its own undo step.
"""

import json as _json
import os as _os
import socket as _socket
import threading as _threading

__all__ = ["Error", "call"]


class Error(Exception):
    """A command that did nothing, and why."""

    def __init__(self, code, message, param=None, allowed=None, index=None):
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message
        self.param = param
        self.allowed = allowed
        self.index = index


_lock = _threading.Lock()
_link = None


def _endpoint():
    port = _os.environ.get("TECTA_SCRIPT_PORT")
    if port:
        return int(port), _os.environ["TECTA_SCRIPT_SECRET"]
    path = _os.path.join(_os.environ.get("LOCALAPPDATA", ""), "TECTA", "mcp.json")
    try:
        with open(path, encoding="utf-8") as file:
            data = _json.load(file)
        return data["port"], data["secret"]
    except (OSError, ValueError, KeyError):
        raise Error(
            "not_running",
            "TECTA is not running, or its AI connection is off (TECTA menu > AI connection)",
        ) from None


def _exchange(stream, message):
    stream.write((_json.dumps(message, allow_nan=False) + "\n").encode("utf-8"))
    stream.flush()
    line = stream.readline()
    if not line:
        raise ConnectionError("TECTA closed the connection")
    return _json.loads(line)


def _connect():
    port, secret = _endpoint()
    with _socket.create_connection(("127.0.0.1", port), timeout=10) as sock:
        sock.settimeout(None)
        stream = sock.makefile("rwb")
    _exchange(stream, {"secret": secret})
    return stream


def call(_command, /, **arguments):
    """Runs one command and returns its result."""
    global _link
    arguments = {key[:-1] if key.endswith("_") else key: value for key, value in arguments.items()}
    with _lock:
        try:
            if _link is None:
                _link = _connect()
            answer = _exchange(_link, {"command": _command, "arguments": arguments})
        except (OSError, ValueError) as error:
            if isinstance(error, ValueError) and _link is None:
                raise
            _link = None
            raise Error("no_connection", f"Cannot reach TECTA: {error}") from error
    if "error" in answer:
        error = answer["error"]
        raise Error(
            error.get("code"),
            error.get("message"),
            error.get("param"),
            error.get("allowed"),
            error.get("index"),
        )
    return answer["ok"]


class _Name:
    """`tecta.wall.create` stands for the command "wall.create"."""

    def __init__(self, name):
        self._name = name

    def __getattr__(self, part):
        if part.startswith("_"):
            raise AttributeError(part)
        return _Name(f"{self._name}.{part}")

    def __call__(self, /, **arguments):
        return call(self._name, **arguments)

    def __repr__(self):
        return f"<TECTA command {self._name}>"


def __getattr__(name):
    if name.startswith("_"):
        raise AttributeError(name)
    return _Name(name)
