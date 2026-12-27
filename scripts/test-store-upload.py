"""Use one real connection per process so every read proves restart visibility."""
import http.client
from pathlib import Path
import select
import subprocess
import sys
import tempfile


def exchange(root, expected, data=None, swap_to=None):
    with subprocess.Popen([sys.argv[1], root], stdout=subprocess.PIPE) as proc:
        try:
            assert select.select([proc.stdout], [], [], 5)[0], "server startup timeout"
            ready = proc.stdout.readline().decode().strip()
            assert ready.startswith("Ready 127.0.0.1:"), ready
            if swap_to is not None:
                root.rename(root.with_name("pinned"))
                root.symlink_to(swap_to, target_is_directory=True)
            conn = http.client.HTTPConnection("127.0.0.1", int(ready.split(":")[-1]), timeout=4)
            try:
                headers = {"Connection": "close"}
                if data is None:
                    conn.request("GET", "/sample", headers=headers)
                else:
                    headers["Content-Type"] = "multipart/form-data; boundary=store"
                    body = (b'--store\r\nContent-Disposition: form-data; name="file"; '
                            b'filename="untrusted.bin"\r\n\r\n' + data + b'\r\n--store--\r\n')
                    conn.request("POST", "/sample", body, headers)
                reply = conn.getresponse()
                assert reply.status == expected, (ready, reply.status, expected)
                result = reply.read()
            finally:
                conn.close()
            assert proc.wait(timeout=4) == 0
            return result
        finally:
            if proc.poll() is None:
                proc.kill()


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp) / "private"
    root.mkdir(mode=0o700)
    payload = bytes(range(256))
    exchange(root, 404)
    assert exchange(root, 201, payload) == b"/sample"
    assert [p.name for p in root.iterdir()] == ["blob-sample"]
    exchange(root, 413, payload + b"x")
    assert exchange(root, 200) == payload
    outside = Path(tmp) / "outside"
    outside.write_bytes(b"sentinel")
    path = root / "blob-sample"
    path.unlink()
    path.symlink_to(outside)
    exchange(root, 500)
    exchange(root, 500, b"replacement")
    assert outside.read_bytes() == b"sentinel" and path.is_symlink()
    path.unlink()
    decoy = Path(tmp) / "decoy"
    decoy.mkdir(mode=0o700)
    exchange(root, 201, b"pinned write", swap_to=decoy)
    assert (Path(tmp) / "pinned/blob-sample").read_bytes() == b"pinned write"
    assert not list(decoy.iterdir())
    print("Multipart upload, bounded restart read, symlink rejection and pinned root passed.")
