"""Capture TypeDB query requests without retaining credentials or answer payloads.

The local TCP tap is for isolated, plaintext perf servers only. It decodes the
HTTP/2 DATA and TypeDB 3.13–3.14 protobuf envelopes using the standard library.
Unknown given-value kinds fail closed rather than silently changing a replay.
"""

from __future__ import annotations

import errno
import socket
import struct
import threading
import time
from collections import defaultdict


def fields(data: bytes) -> list[tuple[int, int | bytes]]:
    def integer() -> int:
        nonlocal offset
        value = shift = 0
        while True:
            byte = data[offset]
            offset += 1
            value |= (byte & 127) << shift
            if byte < 128:
                return value
            shift += 7
            if shift > 63:
                raise ValueError("oversized protobuf varint")

    offset = 0
    result = []
    while offset < len(data):
        key = integer()
        kind = key & 7
        if kind == 0:
            value = integer()
        elif kind in (1, 2, 5):
            length = integer() if kind == 2 else {1: 8, 5: 4}[kind]
            value = data[offset : offset + length]
            offset += length
            if offset > len(data):
                raise ValueError("truncated protobuf field")
        else:
            raise ValueError(f"unsupported protobuf wire kind {kind}")
        result.append((key >> 3, value))
    return result


def entry(data: bytes) -> object:
    kind, value = fields(data)[0]
    if kind == 1:
        return None
    if kind != 2:
        raise ValueError("only scalar given entries can be replayed")
    assert isinstance(value, bytes)
    kind, value = fields(value)[0]
    if kind == 1:
        return bool(value)
    if kind == 2:
        assert isinstance(value, int)
        return (value >> 1) ^ -(value & 1)
    if kind == 3:
        assert isinstance(value, bytes)
        return struct.unpack("<d", value)[0]
    if kind == 5:
        assert isinstance(value, bytes)
        return value.decode()
    raise ValueError(f"unsupported given scalar kind {kind}")


def queries(message: bytes) -> list[dict]:
    result = []
    for tag, request in fields(message):
        if tag != 1 or not isinstance(request, bytes):
            continue
        try:
            request_fields = fields(request)
        except (ValueError, IndexError):
            # Other RPCs use the same gRPC envelope, but are not transaction
            # Client messages. Their payloads must not be retained.
            continue
        for tag, query in request_fields:
            if tag != 4 or not isinstance(query, bytes):
                continue
            content = dict(fields(query))
            text = content.get(2)
            if not isinstance(text, bytes):
                continue
            row = {"typeql": text.decode(), "variables": [], "rows": [], "options": {}}
            if 1 in content:
                names = {
                    1: "include_instance_types",
                    2: "prefetch_size",
                    3: "include_query_structure",
                }
                options = content[1]
                assert isinstance(options, bytes)
                for tag, value in fields(options):
                    if tag not in names or not isinstance(value, int):
                        raise ValueError("unsupported TypeDB query option")
                    row["options"][names[tag]] = value if tag == 2 else bool(value)
            if 3 in content:
                given = content[3]
                assert isinstance(given, bytes)
                for tag, value in fields(given):
                    assert isinstance(value, bytes)
                    if tag == 1:
                        row["variables"].append(value.decode())
                    elif tag == 2:
                        entries = []
                        for _, cell in fields(value):
                            assert isinstance(cell, bytes)
                            entries.append(entry(cell))
                        row["rows"].append(entries)
            result.append(row)
    return result


class Frames:
    def __init__(self, emit):
        self.buffer = bytearray()
        self.streams = defaultdict(bytearray)
        self.preface = True
        self.emit = emit

    def feed(self, data: bytes) -> None:
        self.buffer.extend(data)
        if self.preface:
            if len(self.buffer) < 24:
                return
            if self.buffer[:24] != b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n":
                raise ValueError("perf tap requires plaintext HTTP/2")
            del self.buffer[:24]
            self.preface = False
        while len(self.buffer) >= 9:
            length = int.from_bytes(self.buffer[:3], "big")
            if len(self.buffer) < length + 9:
                return
            kind, flags = self.buffer[3:5]
            stream = int.from_bytes(self.buffer[5:9], "big") & 0x7FFFFFFF
            payload = bytes(self.buffer[9 : 9 + length])
            del self.buffer[: 9 + length]
            if kind != 0:
                continue
            if flags & 8:
                payload = payload[1 : len(payload) - payload[0]]
            pending = self.streams[stream]
            pending.extend(payload)
            while len(pending) >= 5:
                size = int.from_bytes(pending[1:5], "big")
                if len(pending) < size + 5:
                    break
                if pending[0]:
                    raise ValueError("compressed gRPC is unsupported by the perf tap")
                for query in queries(bytes(pending[5 : 5 + size])):
                    self.emit(query)
                del pending[: 5 + size]
            if flags & 1:
                self.streams.pop(stream, None)


class Tap:
    def __init__(self, port: int, target: int):
        self.events = []
        self.errors = []
        self.target = target
        self.socket = socket.socket()
        self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        candidates = (
            [port] + [candidate for candidate in range(41720, 41730) if candidate != port]
            if 41720 <= port < 41730
            else [port]
        )
        for candidate in candidates:
            try:
                self.socket.bind(("127.0.0.1", candidate))
                self.port = candidate
                break
            except OSError as error:
                if error.errno != errno.EADDRINUSE:
                    raise
        else:
            self.socket.close()
            raise OSError(errno.EADDRINUSE, "no available owned TCP tap port")
        self.socket.listen()
        self.socket.settimeout(0.2)
        self.stop = threading.Event()
        self.thread = threading.Thread(target=self.accept, daemon=True)
        self.thread.start()

    def accept(self):
        while not self.stop.is_set():
            try:
                client, _ = self.socket.accept()
            except TimeoutError:
                continue
            except OSError:
                return
            upstream = socket.create_connection(("127.0.0.1", self.target))
            for stream in (client, upstream):
                stream.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            decoder = Frames(lambda query: self.events.append((time.perf_counter_ns(), query)))
            for source, dest, capture in ((client, upstream, decoder), (upstream, client, None)):
                threading.Thread(
                    target=self.pipe, args=(source, dest, capture), daemon=True
                ).start()

    def pipe(self, source, dest, decoder):
        try:
            while data := source.recv(65536):
                if decoder:
                    decoder.feed(data)
                dest.sendall(data)
        except OSError:
            pass
        except Exception as error:
            if decoder:
                self.errors.append(str(error))
        finally:
            for stream in (source, dest):
                try:
                    stream.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
                stream.close()

    def since(self, start: int) -> list[dict]:
        if self.errors:
            raise RuntimeError(self.errors)
        return [query for timestamp, query in self.events if timestamp >= start]

    def close(self):
        self.stop.set()
        self.socket.close()
        self.thread.join(timeout=1)
