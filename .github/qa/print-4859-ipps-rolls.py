"""Verify the production catalog using real ipptool over an authenticated loopback TLS connection."""
import base64
import errno
import hmac
import http.server
import os
from pathlib import Path
import pty
import secrets
import select
import signal
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
import time


def attr(tag, name, value):
    if isinstance(value, str):
        value = value.encode("ascii")
    name = name.encode("ascii")
    return struct.pack("!BH", tag, len(name)) + name + struct.pack("!H", len(value)) + value


def size(name, width, max_length):
    return b"".join([
        attr(0x34, name, b""),
        attr(0x4A, "", "x-dimension"),
        attr(0x21, "", struct.pack("!i", width)),
        attr(0x4A, "", "y-dimension"),
        attr(0x33, "", struct.pack("!ii", 5080, max_length)),
        attr(0x37, "", b""),
    ])


def printer_response(body):
    return b"".join([
        body[:2], b"\x00\x00", body[4:8], b"\x01",
        attr(0x47, "attributes-charset", "utf-8"),
        attr(0x48, "attributes-natural-language", "en"),
        b"\x04",
        attr(0x44, "media-supported", "iso_a4_210x297mm"),
        attr(0x44, "", "na_index-4x6_4x6in"),
        attr(0x44, "", "custom_min_4x2in"),
        attr(0x44, "", "custom_max_6x12in"),
        attr(0x44, "media-default", "na_index-4x6_4x6in"),
        size("media-size-supported", 10160, 15240),
        size("", 15240, 30480),
        size("", 10160, 15240),
        b"\x03",
    ])


class Printer(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        if self.path != "/printers/roll" or len(body) < 8 or body[2:4] != b"\x00\x0b":
            self.send_error(400)
            return
        if b"media-size-supported" not in body or body[-1:] != b"\x03":
            self.send_error(400)
            return

        basic = self.headers.get("Authorization", "").removeprefix("Basic ")
        if basic:
            try:
                _, _, given = base64.b64decode(basic, validate=True).partition(b":")
            except ValueError:
                given = b""
        else:
            given = b""
        if not hmac.compare_digest(given, self.server.password):
            self.server.challenge = True
            self.send_response(401)
            self.send_header("WWW-Authenticate", 'Basic realm="Private IPPS fixture"')
            self.send_header("Content-Length", "0")
            self.end_headers()
            return

        self.server.authorized = self.connection.version()
        reply = printer_response(body)
        self.send_response(200)
        self.send_header("Content-Type", "application/ipp")
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)


def run_catalog(binary, directory):
    host = "print-fixture.invalid"
    key = directory / "key.pem"
    cert = directory / "cert.pem"
    subprocess.run(
        [
            "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", f"/CN={host}", "-addext", f"subjectAltName=DNS:{host}",
            "-keyout", str(key), "-out", str(cert),
        ],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    tools = directory / "tools"
    tools.mkdir()
    lpoptions = tools / "lpoptions"
    lpoptions.write_text("#!/bin/sh\nprintf '%s\\n' 'PageSize: *Letter'\n")
    lpoptions.chmod(0o700)

    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Printer) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        server.password = secrets.token_urlsafe(24).encode("ascii")
        server.authorized = None
        server.challenge = False
        env = {
            "PATH": f"{tools}:/usr/bin:/bin",
            "HOME": str(directory),
            "CUPS_USER": "fixture",
            "CUPS_SERVER": f"{host}:{server.server_port}",
            "LC_ALL": "C",
        }
        pid, tty = pty.fork()
        if pid == 0:
            os.execve(binary, [binary], env)

        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        output = bytearray()
        sent = False
        deadline = time.monotonic() + 15
        try:
            while time.monotonic() < deadline:
                if not select.select([tty], [], [], 0.1)[0]:
                    continue
                try:
                    chunk = os.read(tty, 4096)
                except OSError as err:
                    if err.errno != errno.EIO:
                        raise
                    break
                if not chunk:
                    break
                output += chunk
                if not sent and b"Password for" in output:
                    os.write(tty, server.password + b"\n")
                    sent = True
            else:
                os.kill(pid, signal.SIGKILL)
                raise AssertionError("catalog did not finish")
        finally:
            os.close(tty)
            _, status = os.waitpid(pid, 0)
            server.shutdown()
        sanitized = bytes(output).replace(server.password, b"[fixture password]")
        print(sanitized.decode(errors="replace").strip())
        assert os.waitstatus_to_exitcode(status) == 0
        assert sent and server.challenge and server.authorized in ("TLSv1.2", "TLSv1.3")
        print(f"Authenticated the IPP request over {server.authorized}")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="cups-ipps-test-") as scratch:
        run_catalog(os.path.abspath(sys.argv[1]), Path(scratch))
