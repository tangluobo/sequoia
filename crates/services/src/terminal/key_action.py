"""The small SecureCRT-style Python API available to an invoked key script."""
import base64
import codecs
import io
import json
import os
import queue
import re
import runpy
import sys
import threading
import time

wire_in, wire_out = sys.stdin, sys.stdout
sys.stdin = io.StringIO()
sys.stdout = sys.stderr = open(os.devnull, "w", encoding="utf-8")
incoming = queue.Queue(maxsize=64)
arguments = sys.argv[2:]


def read_terminal():
    decoder = codecs.getincrementaldecoder("utf-8")("replace")
    for line in wire_in:
        text = decoder.decode(base64.b64decode(line))
        if incoming.full():
            try:
                incoming.get_nowait()
            except queue.Empty:
                pass
        incoming.put(text)
    incoming.put(None)


def post(name, value):
    wire_out.write(json.dumps({name: value}, ensure_ascii=True) + "\n")
    wire_out.flush()


class Screen:
    Synchronous = False
    IgnoreEscape = True
    MatchIndex = 0

    def __init__(self):
        self.buffer = ""

    def Send(self, text, send_to_screen_only=False):
        if send_to_screen_only:
            raise ValueError("Send with display-only output is unavailable")
        post("send", str(text))

    def _match(self, strings, timeout, ignore_case):
        expires = time.monotonic() + float(timeout) if timeout else None
        patterns = [re.compile(re.escape(k), re.I if ignore_case else 0) for k in strings]
        self.MatchIndex = 0
        while True:
            text = self.buffer
            if self.IgnoreEscape:
                text = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07]*(?:\x07|\x1b\\)", "", text)
            candidates = [(match.start(), index, match.end()) for index, pattern in enumerate(patterns)
                          if (match := pattern.search(text))]
            if candidates:
                at, index, end = min(candidates)
                self.buffer = text[end:]
                self.MatchIndex = index + 1
                return text[:at]
            remaining = None if expires is None else max(0, expires - time.monotonic())
            try:
                part = incoming.get(timeout=remaining)
            except queue.Empty:
                return text
            if part is None:
                return text
            self.buffer = (self.buffer + part)[-65536:]

    def WaitForString(self, text, timeout=0, ignore_case=False):
        self._match([text], timeout, ignore_case)
        return self.MatchIndex != 0

    def WaitForStrings(self, strings, timeout=0, ignore_case=False):
        self._match(list(strings), timeout, ignore_case)
        return self.MatchIndex

    def ReadString(self, strings, timeout=0, ignore_case=False):
        items = [strings] if isinstance(strings, str) else list(strings)
        return self._match(items, timeout, ignore_case)


class Arguments:
    Count = len(arguments)

    def GetArg(self, index):
        return arguments[index]


class Session:
    Connected = True


class CRT:
    Screen = Screen()
    Arguments = Arguments()
    Session = Session()

    @staticmethod
    def Sleep(milliseconds):
        time.sleep(max(0, milliseconds) / 1000)


reader = threading.Thread(target=read_terminal, daemon=True)
reader.start()
try:
    filename = sys.argv[1]
    sys.argv = [filename, *arguments]
    sys.path.insert(0, os.path.dirname(filename))
    runpy.run_path(filename, run_name="__main__", init_globals={"crt": CRT()})
except Exception as error:
    post("error", type(error).__name__)
    sys.exit(1)
finally:
    post("done", None)
    reader.join(timeout=1)
