"""Tailscaled Next 版本适配器（规范 v0.3.0 §3）。

格式：正式版 betaN，测试版 betaN-dev.M；baseline=N。
游标由框架注入：{"baseline": "<当前稳定基线>", "dev_seq": n, "rel_seq": m}。
- next 只推进本通道序号、不改 baseline；正式版版本号即当前稳定基线对应 betaN。
- release 成功后框架调用 bump(baseline) 推进稳定基线并归零两通道序号，
  下一轮 dev 自动落在新基线上（beta(N+1)-dev.M）。
- versionCode 编码通道且全局单调：dev=N*100+M，release=N*100（M 限 0..99）。
五个操作均为纯函数，不写文件、不联网。
"""
import re
import sys

PAT = re.compile(r"^beta(\d+)(?:-(dev)\.(\d+))?$")


class Adapter:
    def resolve(self, v):
        m = PAT.match(v)
        if not m:
            return None
        seq = int(m.group(3) or 0)
        if m.group(2) and seq >= 100:
            return None
        return {"baseline": m.group(1),
                "channel": m.group(2) or "release",
                "seq": seq}

    def validate(self, v):
        return self.resolve(v) is not None

    def next(self, channel, cursor):
        base = cursor["baseline"]
        if channel == "dev":
            seq = int(cursor.get("dev_seq", 0)) + 1
            if seq >= 100:
                raise ValueError("dev 序号溢出(>=100)，需 release 推进基线后继续")
            cursor["dev_seq"] = seq
            return f"beta{base}-dev.{seq}"
        cursor["rel_seq"] = int(cursor.get("rel_seq", 0)) + 1
        return f"beta{base}"

    def bump(self, baseline):
        try:
            n = int(baseline)
        except (TypeError, ValueError):
            raise ValueError(f"非法基线: {baseline!r}")
        return str(n + 1)

    def compare(self, a, b):
        ra, rb = self.resolve(a), self.resolve(b)
        if ra is None or rb is None:
            raise ValueError(f"无法比较: {a}, {b}")
        ka = (int(ra["baseline"]), 0 if ra["channel"] == "dev" else 1, ra["seq"])
        kb = (int(rb["baseline"]), 0 if rb["channel"] == "dev" else 1, rb["seq"])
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
