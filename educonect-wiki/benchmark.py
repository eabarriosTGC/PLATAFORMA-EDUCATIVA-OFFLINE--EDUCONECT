"""Closed-loop HTTP smoke load; standard library only."""
import argparse
import concurrent.futures
import json
import math
import random
import time
import urllib.request
import urllib.parse
import urllib.error
from collections import Counter

FIXTURE = [
    ('A/Portada', 'FIXTURE-D05B-PORTADA'),
    ('A/Observatorio_del_Río', 'FIXTURE-D05B-OBSERVATORIO'),
    ('A/Estación_La_Esperanza', 'FIXTURE-D05B-ESTACION'),
    ('A/Glosario', 'FIXTURE-D05B-GLOSARIO'),
]

def main():
    p = argparse.ArgumentParser()
    p.add_argument("url")
    p.add_argument("--mode", choices=["inventory", "fixture"], default="inventory")
    p.add_argument("--users", type=int, default=30)
    p.add_argument("--seconds", type=int, default=300)
    a = p.parse_args()
    if not 1 <= a.users <= 100 or a.seconds < 1:
        p.error("users must be 1..100 and seconds positive")
    start = time.monotonic()
    deadline = start + a.seconds
    def worker(i):
        rng = random.Random(i)
        times, errors = [], Counter()
        while time.monotonic() < deadline:
            t = time.monotonic()
            try:
                url = a.url
                if a.mode == "fixture":
                    path, marker = rng.choice(FIXTURE)
                    url += "?" + urllib.parse.urlencode({"path": path})
                with urllib.request.urlopen(url, timeout=10) as r:
                    data = json.load(r)
                    if r.status != 200:
                        raise ValueError("unexpected status")
                    if a.mode == "inventory":
                        if not isinstance(data, list):
                            raise ValueError("expected library array")
                    elif not isinstance(data, dict) or marker not in data.get("html", ""):
                        raise ValueError("wrong article content")
                times.append((time.monotonic() - t) * 1000)
            except urllib.error.HTTPError as exc:
                errors[f"HTTP_{exc.code}"] += 1
            except Exception as exc:
                errors[type(exc).__name__] += 1
            time.sleep(min(rng.uniform(1, 3), max(0, deadline-time.monotonic())))
        return times, errors
    with concurrent.futures.ThreadPoolExecutor(max_workers=a.users) as pool:
        results = list(pool.map(worker, range(a.users)))
    elapsed = time.monotonic()-start
    times = sorted(t for ts, _ in results for t in ts)
    failures = Counter()
    for _, counts in results:
        failures.update(counts)
    errors = sum(failures.values())
    def pct(q):
        return round(times[max(0, math.ceil(q*len(times))-1)], 2) if times else None
    total = len(times)+errors
    print(json.dumps({"scope":a.mode,"failure_types":dict(failures),"users":a.users,"elapsed_s":elapsed,"success":len(times),"errors":errors,"error_rate":errors/total if total else None,"requests_per_second":total/elapsed,"p50_ms":pct(.5),"p95_ms":pct(.95),"p99_ms":pct(.99)}, indent=2))
    return int(errors > 0 or not times)
if __name__ == "__main__":
    raise SystemExit(main())
