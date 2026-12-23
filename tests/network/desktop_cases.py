"""Physical desktop acceptance, separate from site network tests and synthetic CI."""
import datetime as dt
import re


VIEWERS = ("windows", "linux", "macos", "android", "ios")
HOSTS = VIEWERS[:3]


def cases():
    for row, viewer in enumerate(VIEWERS):
        for col, host in enumerate(HOSTS):
            direction = f"D{row * len(HOSTS) + col + 1:02}"
            for mode in ("direct", "site"):
                yield {"id": f"{direction}-{mode}", "title": f"{viewer} → {host} · {mode}",
                       "viewer": viewer, "host": host, "mode": mode, "requirements": [direction]}
    for number, title in enumerate(("独立授权门禁", "跨端媒体与身份", "会话中撤权", "路径变化与弱网",
                                    "断网与时间变化", "票据仅消费一次", "用户桌面变化", "传输并行与取消",
                                    "重连与退出残留", "全新安装与卸载"), 1):
        entry = {"id": f"I{number:02}", "title": title, "mode": "site", "requirements": ["integration"]}
        if number == 9:
            entry["hours"] = 72
        yield entry
    for number, title in enumerate(("逐项权限", "多设备授权与撤销", "过期与休眠", "登录和指定地址恢复",
                                    "站点用户归属", "跨网映射"), 1):
        entry = {"id": f"U{number:02}", "title": title, "mode": "site" if number == 5 else "direct",
                 "requirements": ["consent"]}
        if 2 <= number <= 5:
            entry["host"] = "windows"
        yield entry
    for number, (title, hours) in enumerate((("远控", 8), ("服务端", 72), ("无人值守", 72)), 1):
        yield {"id": f"S{number:02}", "title": f"{title}连续运行 {hours} 小时", "hours": hours,
               "requirements": ["soak"]}


CASES = {entry["id"]: entry for entry in cases()}


def validate_lab(value, case):
    entry = CASES.get(case, {})
    mode = value.get("mode")
    if mode not in ("site", "direct") or mode != entry.get("mode", mode):
        raise ValueError("desktop mode does not match case")
    if not re.fullmatch(r"[0-9a-f]{40}", value.get("commit", "")):
        raise ValueError("desktop evidence requires a full source commit")
    hosts = value.get("hosts")
    if not isinstance(hosts, dict):
        raise ValueError("desktop hosts required")
    if case == "S02" or (case is None and hosts.keys() == {"server"}):
        server = hosts.get("server")
        system = server.get("os") if isinstance(server, dict) else None
        if mode != "site" or not isinstance(system, str) or not system.strip():
            raise ValueError("server soak requires a real site server")
        return
    if case == "S03" and mode == "direct" and isinstance(hosts.get("host"), dict) and hosts["host"].get("platform") != "windows":
        raise ValueError("direct unattended soak requires a Windows host")
    for role, platforms in (("viewer", VIEWERS), ("host", HOSTS)):
        target = hosts.get(role)
        if not isinstance(target, dict) or not all(isinstance(target.get(k), str) and target[k].strip()
                                                   for k in ("id", "os", "hardware")):
            raise ValueError(f"missing desktop {role} metadata")
        platform = target.get("platform")
        if platform not in platforms or platform != entry.get(role, platform):
            raise ValueError(f"desktop {role} platform does not match case")
    if hosts["viewer"]["id"].strip().casefold() == hosts["host"]["id"].strip().casefold():
        raise ValueError("desktop evidence requires two distinct devices")


def check_duration(record):
    hours = CASES.get(record["case"], {}).get("hours", 0)
    if hours:
        elapsed = dt.datetime.fromisoformat(record["finished"]) - dt.datetime.fromisoformat(record["start"])
        if min(record["duration_seconds"], elapsed.total_seconds()) < hours * 3600:
            raise ValueError(f"soak evidence requires at least {hours} hours")
