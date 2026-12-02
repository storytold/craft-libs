"""Private, exact-endpoint acceptance for the authored IPP registry and the IPPS extension."""
import http.server
import os
from pathlib import Path
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
from contextlib import ExitStack


PDF = b"%PDF-1.7\n%%EOF\n"
GET_ATTRIBUTES = 11
PRINT_JOB = 2


def attr(tag, name, value):
    name = name.encode("ascii")
    if isinstance(value, str):
        value = value.encode("ascii")
    return struct.pack("!BH", tag, len(name)) + name + struct.pack("!H", len(value)) + value


def int_attr(tag, name, value):
    return attr(tag, name, struct.pack("!i", value))


def response(body, group, attributes):
    return b"".join([
        body[:2], b"\x00\x00", body[4:8], b"\x01",
        attr(0x47, "attributes-charset", "utf-8"),
        attr(0x48, "attributes-natural-language", "en"),
        bytes([group]), *attributes, b"\x03",
    ])


class Printer(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        server = self.server
        server.requests.append((self.path, int.from_bytes(body[2:4], "big")))
        if server.case == "wrong-identity":
            self.send_error(500, "certificate identity should be rejected before the request")
            return
        if self.path != server.path or self.headers.get("Content-Type") != "application/ipp":
            self.send_error(400, "unexpected destination or media type")
            return
        if server.uri.encode("ascii") not in body or len(body) < 8:
            self.send_error(400, "expected exact printer-uri")
            return
        operation = int.from_bytes(body[2:4], "big")
        if server.case == "auth":
            assert operation == GET_ATTRIBUTES
            self.send_response(401)
            self.send_header("WWW-Authenticate", 'Basic realm="Typed IPPS fixture"')
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if server.case == "redirect":
            assert operation == GET_ATTRIBUTES
            self.send_response(302)
            self.send_header("Location", server.redirect)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if operation == GET_ATTRIBUTES:
            reply = response(body, 4, [
                attr(0x42, "printer-name", "Private fixture"),
                int_attr(0x23, "printer-state", 3),
                attr(0x44, "printer-state-reasons", "none"),
                attr(0x22, "printer-is-accepting-jobs", b"\x01"),
                int_attr(0x23, "operations-supported", PRINT_JOB),
                int_attr(0x23, "", GET_ATTRIBUTES),
                attr(0x49, "document-format-supported", "application/pdf"),
            ])
        elif operation == PRINT_JOB and body.endswith(b"\x03" + PDF):
            reply = response(body, 2, [
                int_attr(0x21, "job-id", 317),
                int_attr(0x23, "job-state", 3),
            ])
        else:
            self.send_error(400, "unexpected operation or PDF")
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/ipp")
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)


def run_openssl(*arguments):
    subprocess.run(["openssl", *arguments], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def make_roots(directory):
    root, key = directory / "root.pem", directory / "root.key"
    run_openssl(
        "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        "-subj", "/CN=Private Typed IPPS Fixture CA", "-addext", "basicConstraints=critical,CA:TRUE",
        "-keyout", str(key), "-out", str(root),
    )
    return root, key


def make_tls(directory, root, root_key, ip):
    key, cert, csr = (directory / f"leaf-{ip}.{suffix}" for suffix in ("key", "pem", "csr"))
    run_openssl(
        "req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", f"/CN={ip}",
        "-addext", f"subjectAltName=IP:{ip}", "-keyout", str(key), "-out", str(csr),
    )
    run_openssl(
        "x509", "-req", "-in", str(csr), "-CA", str(root), "-CAkey", str(root_key), "-CAcreateserial",
        "-days", "1", "-copy_extensions", "copy", "-out", str(cert),
    )
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    return context


def start(stack, case, tls):
    server = stack.enter_context(http.server.ThreadingHTTPServer(("127.0.0.1", 0), Printer))
    if tls is not None:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
    scheme = "ipps" if tls is not None else "ipp"
    server.case = case
    server.path = f"/ipp/{case}"
    server.uri = f"{scheme}://127.0.0.1:{server.server_port}{server.path}"
    server.requests = []
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    stack.callback(server.shutdown)
    return server


def verify(binary, directory):
    root, key = make_roots(directory)
    trusted = make_tls(directory, root, key, "127.0.0.1")
    wrong = make_tls(directory, root, key, "127.0.0.2")
    with ExitStack() as stack:
        plain = start(stack, "plain", None)
        secure = start(stack, "secure", trusted)
        wrong_identity = start(stack, "wrong-identity", wrong)
        auth = start(stack, "auth", trusted)
        redirect = start(stack, "redirect", trusted)
        # Keep the refused fixture address reserved without listening.
        offline = stack.enter_context(socket.socket())
        offline.bind(("127.0.0.1", 0))
        offline_uri = f"ipps://127.0.0.1:{offline.getsockname()[1]}/ipp/offline"
        redirect.redirect = f"http://127.0.0.1:{plain.server_port}/wrong-destination"
        proxy = f"http://127.0.0.1:{plain.server_port}/"
        env = dict(os.environ, SSL_CERT_FILE=str(root), HTTPS_PROXY=proxy, HTTP_PROXY=proxy, NO_PROXY="")
        subprocess.run(
            [binary, plain.uri, secure.uri, offline_uri, wrong_identity.uri, auth.uri, redirect.uri],
            env=env, timeout=30, check=True,
        )
        for server in (plain, secure):
            assert [op for _, op in server.requests] == [GET_ATTRIBUTES, GET_ATTRIBUTES, PRINT_JOB], server.requests
            assert all(path == server.path for path, _ in server.requests), server.requests
        assert wrong_identity.requests == [], wrong_identity.requests
        assert auth.requests == [(auth.path, GET_ATTRIBUTES)], auth.requests
        assert redirect.requests == [(redirect.path, GET_ATTRIBUTES)], redirect.requests
        print("Exact endpoints and HTTP/IPP bodies observed. No job reached a decoy, proxy or rejected endpoint.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="typed-ipps-fixture-") as directory:
        verify(os.path.abspath(sys.argv[1]), Path(directory))
