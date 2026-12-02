"""Exercise stock noninteractive failure and authenticated catalog transport in a private loopback fixture.

The fixture supplies its own libcups credential callback only for the authenticated case.
That case covers the protocol and catalog mapping. It does not configure or test desktop credential stores.
"""
import base64
import hmac
import http.server
import os
from pathlib import Path
import secrets
import ssl
import struct
import subprocess
import sys
import tempfile
import threading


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

    def handle_expect_100(self):
        # CUPS sends the IPP body before waiting for a response.
        return True

    def check_auth(self):
        basic = self.headers.get("Authorization", "").removeprefix("Basic ")
        if basic:
            try:
                _, _, given = base64.b64decode(basic, validate=True).partition(b":")
            except ValueError:
                given = b""
        else:
            given = b""
        if hmac.compare_digest(given, self.server.password):
            return True

        self.close_connection = True
        self.send_response(401)
        self.send_header("WWW-Authenticate", 'Basic realm="Private IPPS fixture"')
        self.send_header("Connection", "close")
        self.send_header("Content-Length", "0")
        self.end_headers()
        self.server.challenge = True
        return False

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        if not self.check_auth():
            return
        if self.path != "/printers/roll" or len(body) < 8 or body[2:4] != b"\x00\x0b":
            self.send_error(400, "Expected Get-Printer-Attributes for the fixture queue")
            return
        if b"media-size-supported" not in body or body[-1:] != b"\x03":
            self.send_error(400, "Expected a metadata-only request for media sizes")
            return

        self.server.authorized = self.connection.version()
        reply = printer_response(body)
        self.send_response(200)
        self.send_header("Content-Type", "application/ipp")
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)


def credential_hook(directory, tools):
    # Stock ipptool's console callback writes its prompt into the XML stream.
    # Supply a disposable credential through libcups for this fixture only.
    source = directory / "fixture-auth.c"
    library = directory / "fixture-auth.so"
    source.write_text(r"""
#include <cups/cups.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *password(const char *prompt, http_t *http, const char *method, const char *resource, void *data) {
    (void)prompt;
    (void)http;
    (void)method;
    (void)resource;
    (void)data;
    const char *path = getenv("CUPS_FIXTURE_PASSWORD_FILE");
    static char secret[128];
    if (!path) return NULL;
    FILE *file = fopen(path, "r");
    if (!file) return NULL;
    char *result = fgets(secret, sizeof(secret), file);
    fclose(file);
    if (!result) return NULL;
    secret[strcspn(secret, "\r\n")] = '\0';
    return secret;
}

__attribute__((constructor))
static void install_callback(void) {
    cupsSetPasswordCB2(password, NULL);
}
""")
    subprocess.run(["cc", "-shared", "-fPIC", "-o", str(library), str(source), "-lcups"], check=True)
    ipptool = tools / "ipptool"
    ipptool.write_text(
        '#!/bin/bash\n'
        'if [ -n "${CUPS_FIXTURE_AUTH_LIBRARY:-}" ]; then\n'
        '  set -o pipefail\n'
        '  LD_PRELOAD="$CUPS_FIXTURE_AUTH_LIBRARY" /usr/bin/ipptool "$@" 2>>"$CUPS_FIXTURE_DIAGNOSTICS" | tee "$CUPS_FIXTURE_REPORT"\n'
        '  status=$?\n'
        '  printf "ipptool process status %s\\n" "$status" >>"$CUPS_FIXTURE_DIAGNOSTICS"\n'
        '  exit "$status"\n'
        'fi\n'
        'exec /usr/bin/ipptool "$@" 2>>"$CUPS_FIXTURE_DIAGNOSTICS"\n'
    )
    ipptool.chmod(0o700)
    return library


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
    library = credential_hook(directory, tools)

    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.maximum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(cert, key)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Printer) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        server.password = secrets.token_urlsafe(24).encode("ascii")
        secret_file = directory / "fixture-password"
        with os.fdopen(os.open(secret_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as file:
            file.write(server.password)
        server.authorized = None
        server.challenge = False
        diagnostics = directory / "ipptool-diagnostics"
        report = directory / "ipptool-report"
        env = {
            "PATH": f"{tools}:/usr/bin:/bin",
            "HOME": str(directory),
            "CUPS_USER": "fixture",
            "CUPS_SERVER": f"{host}:{server.server_port}",
            "CUPS_FIXTURE_DIAGNOSTICS": str(diagnostics),
            "CUPS_FIXTURE_REPORT": str(report),
            "LC_ALL": "C",
        }
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            refused = subprocess.run(
                [binary, "without-credential"], env=env, stdin=subprocess.DEVNULL,
                capture_output=True, timeout=8, start_new_session=True,
            )
            sanitized = (refused.stdout + refused.stderr).replace(server.password, b"[fixture password]")
            print(sanitized.decode(errors="replace").strip())
            if refused.returncode != 0 or not server.challenge:
                print(diagnostics.read_text(errors="replace").replace(server.password.decode(), "[fixture password]"))
            assert refused.returncode == 0
            assert server.challenge and server.authorized is None
            server.challenge = False

            # This callback is injected only into the real ipptool of this QA process.
            # It validates TLS, HTTP authentication and catalog data, not desktop credential stores.
            env["CUPS_FIXTURE_AUTH_LIBRARY"] = str(library)
            env["CUPS_FIXTURE_PASSWORD_FILE"] = str(secret_file)
            result = subprocess.run(
                [binary], env=env, stdin=subprocess.DEVNULL,
                capture_output=True, timeout=8, start_new_session=True,
            )
        finally:
            server.shutdown()
        sanitized = (result.stdout + result.stderr).replace(server.password, b"[fixture password]")
        print(sanitized.decode(errors="replace").strip())
        if result.returncode != 0:
            print(diagnostics.read_text(errors="replace").replace(server.password.decode(), "[fixture password]"))
            print(report.read_text(errors="replace").replace(server.password.decode(), "[fixture password]")[:10000])
            print(f"Fixture observed authenticated transport: {server.authorized!r}")
        assert result.returncode == 0
        assert server.challenge and server.authorized in ("TLSv1.2", "TLSv1.3")
        print(f"Authenticated the IPP request over {server.authorized}")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="cups-ipps-test-") as scratch:
        run_catalog(os.path.abspath(sys.argv[1]), Path(scratch))
