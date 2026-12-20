"""Tailscaled Next 版本适配器（规范 §3）。
格式：正式版 betaN，测试版 betaN-dev.M。
baseline=N；dev 序号与 release 序号分通道记录；compare 全序。
versionCode 编码通道且全局单调：dev=N*100+M，release=N*100。
"""
import re
import sys

PAT = re.compile(r"^beta(\d+)(?:-(dev)\.(\d+))?$")


class Adapter:
    def resolve(self, v):
        m = PAT.match(v)
        if not m:
            return None
        return {"baseline": m.group(1), "channel": m.group(2) or "release",
                "seq": int(m.group(3) or 0)}

    def validate(self, v):
        return PAT.match(v) is not None

    def next(self, channel, cursor):
        base = int(cursor.get("baseline", "1004"))
        if channel == "dev":
            cursor["dev_seq"] = cursor.get("dev_seq", 0) + 1
            return f"beta{base}-dev.{cursor['dev_seq']}"
        cursor["rel_seq"] = cursor.get("rel_seq", 0) + 1
        return f"beta{base + cursor['rel_seq']}"

    def compare(self, a, b):
        ra, rb = self.resolve(a), self.resolve(b)
        if ra is None or rb is None:
            raise ValueError(f"无法比较: {a}, {b}")
        ka = (int(ra["baseline"]), ra["seq"], 0 if ra["channel"] == "dev" else 1)
        kb = (int(rb["baseline"]), rb["seq"], 0 if rb["channel"] == "dev" else 1)
        return (ka > kb) - (ka < kb)

    def code(self, v):
        r = self.resolve(v)
        if not r:
            raise ValueError(f"非法版本: {v}")
        return int(r["baseline"]) * 100 + r["seq"]


if __name__ == "__main__":
    ad = Adapter()
    cmd = sys.argv[1]
    if cmd == "code":
        print(ad.code(sys.argv[2]))
    elif cmd == "resolve":
        import json
        print(json.dumps(ad.resolve(sys.argv[2]), ensure_ascii=False))
    else:
        print("usage: version.py code|resolve <version>", file=sys.stderr)
        sys.exit(10)
