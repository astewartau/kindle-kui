#!/usr/bin/env python3
"""Zero-dependency interactive desktop simulator for KUI (opens in any browser).

Usage:
    python3 kui/sim.py
Then open http://127.0.0.1:8765 — click to tap, drag left/right to swipe!
"""
import http.server
import os
import subprocess
import tempfile
import threading
import urllib.parse

KUI_DIR = os.path.dirname(os.path.abspath(__file__))
PORT = 8765
HTML = """<!doctype html>
<html>
<head>
<meta charset="utf-8">
<title>KUI Desktop Simulator (PW5 1236x1648)</title>
<style>
  body { margin: 0; background: #1e1e1e; color: #eee; font-family: system-ui, sans-serif;
         display: flex; flex-direction: column; align-items: center; padding: 14px; user-select: none; }
  .bar { display: flex; gap: 10px; align-items: center; margin-bottom: 12px; }
  button { background: #333; color: #fff; border: 1px solid #555; border-radius: 8px;
           padding: 6px 14px; cursor: pointer; font-size: 13px; }
  button:hover { background: #444; }
  .hint { color: #aaa; font-size: 13px; margin-left: 8px; }
  .bezel { background: #111; padding: 18px; border-radius: 24px; box-shadow: 0 12px 40px rgba(0,0,0,.6); }
  img { display: block; width: 618px; height: 824px; background: #fff; border-radius: 4px; cursor: pointer; }
</style>
</head>
<body>
  <div class="bar">
    <button onclick="send('WAKE')">Wake / Home</button>
    <button onclick="send('RECOVERY')">Toggle Recovery Screen</button>
    <span class="hint">Click to tap &middot; Drag left/right to swipe</span>
  </div>
  <div class="bezel">
    <img id="screen" src="/frame.png" draggable="false" />
  </div>
<script>
const img = document.getElementById('screen');
let sx = 0, sy = 0, st = 0;
async function send(cmd) {
  await fetch('/cmd?c=' + encodeURIComponent(cmd));
  img.src = '/frame.png?t=' + Date.now();
}
img.addEventListener('pointerdown', e => { sx = e.offsetX; sy = e.offsetY; st = Date.now(); });
img.addEventListener('pointerup', e => {
  const dx = e.offsetX - sx, dy = e.offsetY - sy;
  const scaleX = 1236 / img.clientWidth, scaleY = 1648 / img.clientHeight;
  if (Math.abs(dx) > 45 && Math.abs(dx) > Math.abs(dy) * 1.4) {
    send((dx < 0 ? 'SWIPE_LEFT ' : 'SWIPE_RIGHT ') + Math.round(sy * scaleY));
  } else if (Date.now() - st >= 550) {
    send('LONG ' + Math.round(e.offsetX * scaleX) + ' ' + Math.round(e.offsetY * scaleY));
  } else {
    send('TAP ' + Math.round(e.offsetX * scaleX) + ' ' + Math.round(e.offsetY * scaleY));
  }
});
</script>
</body>
</html>
"""


def main():
    bin_path = os.path.join(KUI_DIR, "target", "release", "kui")
    if not os.path.exists(bin_path):
        print("Building native desktop KUI binary...")
        subprocess.run(["cargo", "build", "--release"], cwd=KUI_DIR, check=True)

    frame_path = os.path.join(tempfile.gettempdir(), "kui_sim_frame.png")
    proc = subprocess.Popen(
        [bin_path, "--sim-pipe", frame_path],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        bufsize=1,
    )
    proc.stdout.readline()  # Wait for initial FRAME
    lock = threading.Lock()

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, fmt, *args):
            pass

        def do_GET(self):
            parsed = urllib.parse.urlparse(self.path)
            if parsed.path == "/":
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.end_headers()
                self.wfile.write(HTML.encode())
            elif parsed.path == "/frame.png":
                with lock:
                    with open(frame_path, "rb") as f:
                        data = f.read()
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                self.wfile.write(data)
            elif parsed.path == "/cmd":
                qs = urllib.parse.parse_qs(parsed.query)
                cmd = qs.get("c", [""])[0].strip()
                if cmd:
                    with lock:
                        proc.stdin.write(cmd + "\n")
                        proc.stdin.flush()
                        proc.stdout.readline()
                self.send_response(204)
                self.end_headers()
            else:
                self.send_response(404)
                self.end_headers()

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    print(f"KUI Simulator running at http://127.0.0.1:{PORT}  (Ctrl+C to stop)")
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        try:
            proc.stdin.write("QUIT\n")
            proc.stdin.flush()
            proc.terminate()
        except Exception:
            pass


if __name__ == "__main__":
    main()
