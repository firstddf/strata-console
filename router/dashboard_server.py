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
import datetime
import threading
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
STRATA_ROOT = Path("F:/Strata")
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



# --- Daily/monthly usage aggregation (sampled every 60s, persisted across restarts) ---
PRICES = {
    "model": "deepseek-flash (DeepSeek-V4.1-Flash-1214)",
    "unit": "CNY / 1M tokens",
    "off_peak": {"input_cache_hit": 0.02, "input_cache_miss": 1.0, "output": 4.0},
    "peak": {"input_cache_hit": 0.04, "input_cache_miss": 2.0, "output": 8.0},
    "peak_hours": "Beijing time Mon-Fri 9:00-12:00, 14:00-18:00 (excluding holidays); all other time slots are idle",
    "source": "https://api-docs.deepseek.com/zh-cn/quick_start/pricing/",
}
HISTORY_PATH = ROOT / "usage-history.json"
# Electricity rate for net-savings estimate; adjust to your local rate (CNY per kWh).
ELECTRICITY_CNY_PER_KWH = 0.608
# Average GPU power (W) assumed for the pre-sampling period of each day; adjust to taste.
AVG_GPU_POWER_W_EST = 150.0
_HISTORY_LOCK = threading.Lock()
_HISTORY = {"offset": [0, 0, 0, 0], "last": [0, 0, 0, 0], "days": {}}


def _cost(hit, miss, out):
    p = PRICES["off_peak"]
    return (hit * p["input_cache_hit"] + miss * p["input_cache_miss"] + out * p["output"]) / 1e6


def _slot_rate(dt_bj):
    """DeepSeek peak window (Beijing time): Mon-Fri 9:00-12:00, 14:00-18:00; else off-peak.
    Statutory holidays not adjusted (approximation)."""
    if dt_bj.weekday() < 5 and ((9 <= dt_bj.hour < 12) or (14 <= dt_bj.hour < 18)):
        return PRICES["peak"]
    return PRICES["off_peak"]


def _peak_fraction(t0, t1):
    """Fraction of [t0,t1) (epoch seconds) that falls in a Beijing-time peak window."""
    tz8 = datetime.timezone(datetime.timedelta(hours=8))
    peak = 0.0
    cur = t0
    while cur < t1:
        dt = datetime.datetime.fromtimestamp(cur, tz8)
        nxt = (dt.replace(minute=0, second=0, microsecond=0) + datetime.timedelta(hours=1)).timestamp()
        seg = min(nxt, t1) - cur
        if dt.weekday() < 5 and (9 <= dt.hour < 12 or 14 <= dt.hour < 18):
            peak += max(0.0, seg)
        cur += seg
    return peak / max(1.0, t1 - t0)


def _engine_started():
    try:
        st, b = upstream("/v1/status", timeout=4)
        return float(json.loads(b).get("started") or 0.0)
    except Exception:
        return 0.0


def _read_cumulative():
    """(prompt, output, reused, requests) from the router; None when unreachable."""
    try:
        st, b = upstream("/v1/status", timeout=4)
        requests = int(json.loads(b).get("activity", {}).get("requests", 0))
        st2, b2 = upstream("/metrics", timeout=4)
        best_p = best_r = best_o = 0

        def walk(o):
            nonlocal best_p, best_r, best_o
            if isinstance(o, dict):
                v = o.get("prompt_tokens")
                if isinstance(v, (int, float)):
                    best_p = max(best_p, int(v))
                v = o.get("reused_tokens")
                if isinstance(v, (int, float)):
                    best_r = max(best_r, int(v))
                v = o.get("output_tokens")
                if isinstance(v, (int, float)):
                    best_o = max(best_o, int(v))
                for vv in o.values():
                    walk(vv)
            elif isinstance(o, list):
                for v in o:
                    walk(v)

        walk(json.loads(b2))
        if best_p == 0 and best_o == 0:
            return None
        return (best_p, best_o, best_r, requests)
    except Exception:
        return None


def _load_history():
    global _HISTORY
    if HISTORY_PATH.exists():
        try:
            data = json.loads(HISTORY_PATH.read_text(encoding="utf-8"))
            _HISTORY = {"offset": data.get("offset", [0, 0, 0, 0]),
                        "last": data.get("last", [0, 0, 0, 0]),
                        "days": data.get("days", {})}
        except Exception:
            pass


def _save_history():
    try:
        HISTORY_PATH.write_text(json.dumps(_HISTORY, ensure_ascii=False), encoding="utf-8")
    except Exception:
        pass



_LAST_SAMPLE_TS = [0.0]


def _read_power():
    """GPU power draw (W) from telemetry; None when unavailable."""
    try:
        st, b = upstream("/v1/telemetry", timeout=4)
        devs = json.loads(b).get("devices") or []
        if devs:
            return float(devs[0].get("power") or 0.0)
    except Exception:
        pass
    return None


def _sample_once():
    cur = _read_cumulative()
    if cur is None:
        return
    now = time.time()
    elapsed = (now - _LAST_SAMPLE_TS[0]) if _LAST_SAMPLE_TS[0] else 60.0
    _LAST_SAMPLE_TS[0] = now
    power = _read_power()
    kwh = (power * elapsed / 3600000.0) if power is not None else 0.0
    with _HISTORY_LOCK:
        last, off = _HISTORY["last"], _HISTORY["offset"]
        if cur[0] < last[0] or cur[3] < last[3]:  # engine counter reset (service restart)
            off = [off[i] + last[i] for i in range(4)]
            last = [0, 0, 0, 0]
            _HISTORY["offset"], _HISTORY["last"] = off, last
        delta = [cur[i] - last[i] for i in range(4)]
        _HISTORY["last"] = cur
        day = datetime.date.today().isoformat()
        d = _HISTORY["days"].setdefault(day, {"hit": 0, "miss": 0, "out": 0, "req": 0, "kwh": 0.0})
        if "cost_op" not in d:  # backfill: bill the pre-existing aggregates once
            op_all = round(_cost(d["hit"], d["miss"], d["out"]), 6)
            day0 = datetime.datetime.combine(datetime.date.today(), datetime.time.min,
                                             datetime.timezone(datetime.timedelta(hours=8))).timestamp()
            st = _engine_started()
            f = _peak_fraction(st if st else day0, now) if st else 0.0
            d["cost_op"] = op_all
            d["cost_tou"] = round(op_all * (1.0 + f), 6)  # time-weighted approximation for pre-sampler volume
        if "kwh_pre" not in d:  # backfill pre-sampler electricity with a constant average power
            day0 = datetime.datetime.combine(datetime.date.today(), datetime.time.min,
                                             datetime.timezone(datetime.timedelta(hours=8))).timestamp()
            st = _engine_started()
            t0 = max(st, day0) if st else day0
            d["kwh"] = round(d.get("kwh", 0.0) + AVG_GPU_POWER_W_EST * max(0.0, now - t0) / 3600000.0, 6)
            d["kwh_pre"] = True
        if any(x > 0 for x in delta):
            hit = max(0, delta[2])
            miss = max(0, delta[0] - delta[2])
            out = max(0, delta[1])
            d["hit"] += hit
            d["miss"] += miss
            d["out"] += out
            d["req"] += max(0, delta[3])
            p_op = PRICES["off_peak"]
            p_tou = _slot_rate(datetime.datetime.now(datetime.timezone(datetime.timedelta(hours=8))))
            d["cost_op"] = round(d.get("cost_op", 0.0) + (hit * p_op["input_cache_hit"] + miss * p_op["input_cache_miss"] + out * p_op["output"]) / 1e6, 6)
            d["cost_tou"] = round(d.get("cost_tou", 0.0) + (hit * p_tou["input_cache_hit"] + miss * p_tou["input_cache_miss"] + out * p_tou["output"]) / 1e6, 6)
        if kwh > 0:
            d["kwh"] = d.get("kwh", 0.0) + kwh
        _save_history()


def _sampler_loop():
    _load_history()
    while True:
        _sample_once()
        time.sleep(60)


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
        if p == "/api/usage-history":
            with _HISTORY_LOCK:
                days = {}
                for d, s in _HISTORY["days"].items():
                    cost = s.get("cost_op")
                    if cost is None:
                        cost = _cost(s["hit"], s["miss"], s["out"])
                    cost_tou = s.get("cost_tou", cost)
                    elec = round(float(s.get("kwh", 0.0)) * ELECTRICITY_CNY_PER_KWH, 4)
                    days[d] = dict(s, cost=round(cost, 4), cost_tou=round(cost_tou, 4),
                                   elec_cost=elec, net=round(cost - elec, 4), net_tou=round(cost_tou - elec, 4))
            months = {}
            for d, s in days.items():
                mo = months.setdefault(d[:7], {"hit": 0, "miss": 0, "out": 0, "req": 0, "kwh": 0.0,
                                              "cost": 0.0, "cost_tou": 0.0, "elec_cost": 0.0, "net": 0.0, "net_tou": 0.0})
                for k in ("hit", "miss", "out", "req"):
                    mo[k] += s[k]
                mo["kwh"] += float(s.get("kwh", 0.0))
                for k in ("cost", "cost_tou", "elec_cost", "net", "net_tou"):
                    mo[k] = round(mo[k] + s[k], 4)
            today = datetime.date.today().isoformat()
            this_month = today[:7]
            empty = {"hit": 0, "miss": 0, "out": 0, "req": 0, "kwh": 0.0, "cost": 0.0, "cost_tou": 0.0,
                     "elec_cost": 0.0, "net": 0.0, "net_tou": 0.0}
            grand = {k: sum(s[k] for s in days.values()) for k in ("hit", "miss", "out", "req")}
            for k in ("cost", "cost_tou", "elec_cost", "net", "net_tou"):
                grand[k] = round(sum(s[k] for s in days.values()), 4)
            grand["kwh"] = round(sum(float(s.get("kwh", 0.0)) for s in days.values()), 4)
            self._json({
                "days": days,
                "months": months,
                "today": today,
                "this_month": this_month,
                "today_stats": dict(days.get(today, empty)),
                "month_stats": dict(months.get(this_month, empty)),
                "grand": grand,
                "prices": dict(PRICES, electricity={
                    "rate_cny_per_kwh": ELECTRICITY_CNY_PER_KWH,
                    "note": "GPU power sampling only (system overhead excluded); adjust ELECTRICITY_CNY_PER_KWH",
                }, time_of_use={
                    "rule": "Per-minute slot billing after sampler start; pre-sampler volume time-weighted by engine-uptime peak fraction; holidays not adjusted (approximation)",
                }),
            })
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
    threading.Thread(target=_sampler_loop, daemon=True).start()
    print(f"StrataRouter dashboard: http://{HOST}:{PORT}/  upstream={UPSTREAM}", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
