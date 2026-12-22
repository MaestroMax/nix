#VC: an empty binary cache that answers every lookup after a delay
import http.server, sys, time
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/nix-cache-info":
            body = b"StoreDir: /dev/shm/r/store\nWantMassQuery: 1\n"
            self.send_response(200); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
            return
        time.sleep(float(sys.argv[1])); self.send_response(404); self.send_header("Content-Length", "0"); self.end_headers()
    do_HEAD = do_GET
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(("127.0.0.1", 8123), Handler).serve_forever()
