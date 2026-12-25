#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""StrataRouter local dashboard server.

Serves monitor.html and a tiny same-origin API on 127.0.0.1:9933:
  GET  /api/ping      -> liveness of this proxy + upstream reachability
  GET  /api/snapshot  -> merged /health, /v1/status, /v1/telemetry, /metrics from 127.0.0.1:9931
  GET  /api/versions  -> local Strata component versions
  POST /api/load      -> proxy to the router's POST /load
  POST /api/unload    -> proxy to the router's POST /unload
The bearer key is read from api-key.txt and never sent to the browser.
"""
import json
import os
import sys
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parent
HOST = "127.0.0.1"
PORT = 9933
UPSTREAM = "http://127.0.0.1:9931"
KEY = (ROOT / "api-key.txt").read_text(encoding="utf-8").strip()

# Version file paths
STRATA_ROOT = Path(os.environ.get("STRATA_DIR", "C:/Strata"))  # set STRATA_DIR to your Strata install root
LOCALAPPDATA = Path(os.environ.get("LOCALAPPDATA", str(Path.home() / "AppData/Local")))
STRATA_APPDATA = LOCALAPPDATA / "Strata"
CONTROL_VERSION_FILE = STRATA_ROOT / "control" / "VERSION"
ENGINE_COMPONENTS_DIR = STRATA_APPDATA / "components" / "engine"
SHAPES_DIR = STRATA_APPDATA / "components" / "shapes"


def get_desktop_app_version():
    """Get Strata Desktop App version from strata-desktop.exe"""
    exe_path = STRATA_ROOT / "strata-desktop.exe"
    if not exe_path.exists():
        return None
    
    try:
        import subprocess
        result = subprocess.run(
            ["powershell.exe", "-NoProfile", "-Command", 
             f"(Get-Item '{exe_path}').VersionInfo.ProductVersion"],
            capture_output=True, text=True, timeout=5
        )
        if result.returncode == 0 and result.stdout.strip():
            return result.stdout.strip()
    except Exception:
        pass
    
    return None


def get_control_version():
    """Get Strata Control version from VERSION file"""
    if not CONTROL_VERSION_FILE.exists():
        return None
    try:
        return CONTROL_VERSION_FILE.read_text(encoding="utf-8").strip()
    except Exception:
        return None


def get_engine_component_versions():
    """Get all engine component versions from BUILD.json files"""
    versions = {}
    if not ENGINE_COMPONENTS_DIR.exists():
        return versions
    
    for subdir in ENGINE_COMPONENTS_DIR.iterdir():
        if not subdir.is_dir():
            continue
        
        build_json = subdir / "BUILD.json"
        if build_json.exists():
            try:
                data = json.loads(build_json.read_text(encoding="utf-8"))
                version = data.get("version")
                if version:
                    # Extract version from directory name (e.g., "0.1.83-windows-x86_64-cuda-cuda12")
                    versions[subdir.name] = version
            except Exception:
                pass
    
    return versions


def get_shape_engine_versions():
    """Get all shape engine versions"""
    versions = {}
    if not SHAPES_DIR.exists():
        return versions
    
    for shape_dir in SHAPES_DIR.iterdir():
        if not shape_dir.is_dir():
            continue
        
        # Look for BUILD.json in shapes/<name>/engine/<version>/BUILD.json
        engine_dir = shape_dir / "engine"
        if not engine_dir.exists():
            continue
        
        for version_dir in engine_dir.iterdir():
            if not version_dir.is_dir():
                continue
            
            build_json = version_dir / "BUILD.json"
            if build_json.exists():
                try:
                    data = json.loads(build_json.read_text(encoding="utf-8"))
                    version = data.get("version")
                    if version:
                        versions[shape_dir.name] = version
                except Exception:
                    pass
    
    return versions


def get_current_engine_version(metrics_data):
    """Get the currently active engine version from metrics"""
    if not metrics_data:
        return None
    
    engine = metrics_data.get("engine", {})
    # Try different fields that might contain the version
    for key in ["version", "engine"]:
        version = engine.get(key)
        if version:
            return str(version)
    
    return None


def upstream(path, method="GET", body=None, timeout=10):
    data = body.encode("utf-8") if body is not None else None
    req = urllib.request.Request(UPSTREAM + path, data=data, method=method,
                                 headers={"Authorization": "Bearer " + KEY, "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.status, r.read()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def _send(self, code, body, ctype="application/json; charset=utf-8"):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def _json(self, obj, code=200):
        self._send(code, json.dumps(obj, ensure_ascii=False).encode("utf-8"))

    def do_GET(self):
        p = urlparse(self.path).path
        if p in ("/", "/index.html"):
            self._send(200, (ROOT / "monitor.html").read_bytes(), "text/html; charset=utf-8")
            return
        if p == "/api/ping":
            try:
                st, b = upstream("/health", timeout=2)
                h = json.loads(b)
                self._json({"ok": True, "service": "strata-router-dashboard", "upstream": True, "loaded": h.get("loaded")})
            except Exception as e:  # noqa: BLE001
                self._json({"ok": True, "service": "strata-router-dashboard", "upstream": False, "error": str(e)[:200]})
            return
        if p == "/api/versions":
            versions = {
                "desktop_app": get_desktop_app_version(),
                "control": get_control_version(),
                "engine_components": get_engine_component_versions(),
                "shape_engines": get_shape_engine_versions(),
            }
            # Try to get current engine version from metrics if available
            try:
                st, b = upstream("/metrics", timeout=3)
                metrics = json.loads(b)
                versions["current_engine"] = get_current_engine_version(metrics)
            except Exception:
                versions["current_engine"] = None
            
            self._json(versions)
            return
        if p == "/api/snapshot":
            out = {"at": time.time()}
            errors = {}
            for key, path in (("health", "/health"), ("status", "/v1/status"), ("telemetry", "/v1/telemetry"), ("metrics", "/metrics?requests=all")):
                try:
                    st, b = upstream(path, timeout=6)
                    out[key] = json.loads(b)
                except Exception as e:  # noqa: BLE001
                    out[key] = None
                    errors[key] = str(e)[:200]
            if errors:
                out["errors"] = errors
            self._json(out)
            return
        self._json({"error": "not found"}, 404)

    def do_POST(self):
        p = urlparse(self.path).path
        n = int(self.headers.get("Content-Length") or 0)
        if n:
            self.rfile.read(n)
        if p in ("/api/load", "/api/unload"):
            target = "/load" if p.endswith("load") else "/unload"
            try:
                st, b = upstream(target, "POST", "{}", timeout=900)
                self._send(st, b)
            except urllib.error.HTTPError as e:
                self._send(e.code, e.read())
            except Exception as e:  # noqa: BLE001
                self._json({"error": str(e)[:300]}, 502)
            return
        self._json({"error": "not found"}, 404)


def main():
    srv = ThreadingHTTPServer((HOST, PORT), Handler)
    srv.daemon_threads = True
    print(f"StrataRouter dashboard: http://{HOST}:{PORT}/  upstream={UPSTREAM}", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
