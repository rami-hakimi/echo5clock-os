#!/usr/bin/env python3
"""Adds the simulator to a real Home Assistant and uses it from there.

Run on Linux, in the environment Home Assistant is installed in:

  uv venv --python 3.14 ha && uv pip install --python ha/bin/python homeassistant
  ha/bin/python tools/ha_full_test.py path/to/linux/e5-sim

Home Assistant runs with an empty temporary configuration, reachable from this computer only. The script
stops only what it started. It needs the internet once, for Home Assistant's own packages.
"""

import asyncio
import json
import pathlib
import subprocess
import sys
import tempfile
import time

import aiohttp

HOST = "http://127.0.0.1:18123"
CONFIG = """
http:
  server_host: 127.0.0.1
  server_port: 18123
api:
config:
logger:
  default: warning
"""


def check(name, ok, detail=""):
    print(f"{'ok  ' if ok else 'FAIL'} {name} {detail}", flush=True)
    if not ok:
        raise SystemExit(1)


async def until(what, seconds=60):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            if result := await what():
                return result
        except aiohttp.ClientError:
            pass
        await asyncio.sleep(0.25)
    return None


async def login(web):
    """Creates the first user. Returns the login token and a function for requests."""
    async def onboarding():
        async with web.get(f"{HOST}/api/onboarding") as r:
            return r.status == 200
    check("Home Assistant started", await until(onboarding, 240))
    user = {"client_id": HOST + "/", "name": "Test", "username": "test", "password": "only-for-this-test", "language": "en"}
    async with web.post(f"{HOST}/api/onboarding/users", json=user) as r:
        code = (await r.json())["auth_code"]
    form = {"client_id": HOST + "/", "grant_type": "authorization_code", "code": code}
    async with web.post(f"{HOST}/auth/token", data=form) as r:
        token = (await r.json())["access_token"]
    head = {"Authorization": "Bearer " + token}

    async def call(method, path, body=None):
        async with web.request(method, HOST + path, json=body, headers=head) as r:
            text = await r.text()
            return r.status, json.loads(text) if text.startswith(("{", "[")) else text

    return token, call


async def use(web, sim, start_sim):
    _, call = await login(web)
    key = sim("key").split()[1]

    async def add(noise_psk):
        """Goes through the dialogue a person sees."""
        _, step = await call("POST", "/api/config/config_entries/flow", {"handler": "esphome"})
        for _ in range(5):
            if step.get("type") != "form":
                break
            answers = {"user": {"host": "127.0.0.1", "port": 16053}, "encryption_key": {"noise_psk": noise_psk}}
            if step.get("errors") and step["step_id"] == "encryption_key":
                break
            _, step = await call("POST", f"/api/config/config_entries/flow/{step['flow_id']}", answers.get(step["step_id"], {}))
        return step

    step = await add("A" * 42 + "E=")
    check("wrong key refused in the dialogue", step.get("errors") == {"base": "invalid_psk"}, str(step.get("errors")))
    await call("DELETE", f"/api/config/config_entries/flow/{step['flow_id']}")
    step = await add(key)
    check("clock added", step.get("type") == "create_entry", str(step.get("title") or step))

    async def states():
        _, found = await call("GET", "/api/states")
        mine = {s["entity_id"]: s for s in found if "echo5clock" in s["entity_id"]}
        # Home Assistant adds selectors for its own voice settings; they may be unavailable without an assistant.
        ours = [s for name, s in mine.items() if not name.startswith("select.")]
        return mine if len(ours) >= 11 and all(s["state"] != "unavailable" for s in ours) else None

    found = await until(states)
    check("entities appear", bool(found), f"{len(found or {})}")
    for name, s in sorted(found.items()):
        print(f"       {name} = {s['state']} {s['attributes'].get('unit_of_measurement', '')}")

    def entity(kind, part):
        return next(e for e in found if e.startswith(kind + ".") and e.endswith(part))

    async def state_is(name, value):
        async def test():
            _, s = await call("GET", f"/api/states/{name}")
            return s["state"] == value
        return bool(await until(test, 15))

    volume, muted = entity("number", "volume"), entity("binary_sensor", "microphone_muted")
    await call("POST", "/api/services/number/set_value", {"entity_id": volume, "value": 42})
    check("volume set from Home Assistant", await state_is(volume, "42.0"))
    sim("mute on")
    check("mute seen in Home Assistant", await state_is(muted, "on"))
    sim("mute broken")
    check("unreadable mute is unknown there", await state_is(muted, "unknown"))
    sim("mute off")
    _, services = await call("GET", "/api/services")
    actions = next(s["services"] for s in services if s["domain"] == "esphome")
    name = next(a for a in actions if a.endswith("add_alarm"))
    status, _ = await call("POST", f"/api/services/esphome/{name}", {"time": "06:30", "days": "weekdays"})
    check("alarm set from Home Assistant", status == 200 and "06:30" in sim("alarms"))
    status, _ = await call("POST", f"/api/services/esphome/{name}", {"time": "30:00", "days": "weekdays"})
    check("bad alarm reported as an error", status >= 400, f"HTTP {status}")

    sim("quit", False)
    check("shown as unavailable when off", await state_is(volume, "unavailable"))
    sim = start_sim()
    check("comes back by itself", await until(lambda: state_is(volume, "42.0"), 90))
    check("the alarm is still there", "06:30" in sim("alarms"))
    status, log = await call("GET", "/api/error_log")
    bad = [line for line in str(log).splitlines() if "esphome" in line.lower() and " ERROR " in line and "time must be HH:MM" not in line]
    check("no ESPHome errors in the log", not bad, "\n".join(bad[:3]))


def start(program, folder, *options):
    """Starts the simulator. Returns it and a function that runs a command in it."""
    p = subprocess.Popen([program, "--headless", "--state", str(folder / "clock.txt"), "--home-assistant",
                          "127.0.0.1:16053", *options], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)

    def run(command, answer=True):
        p.stdin.write(command + "\n")
        p.stdin.flush()
        while answer:
            line = p.stdout.readline()
            if not line:
                raise SystemExit("the simulator has stopped")
            if line.startswith(("ok", "error")):
                return line.strip()
            if not line.startswith("note"):
                raise SystemExit(f"'{command}' came after a command with several lines of answer")
    return p, run


def stop(running):
    for p in reversed(list(running)):
        p.terminate()
        try:
            p.wait(20)
        except subprocess.TimeoutExpired:
            p.kill()


async def main(program):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        folder = pathlib.Path(folder)
        (folder / "configuration.yaml").write_text(CONFIG)
        running = []

        def start_sim():
            p, run = start(program, folder)
            running.append(p)
            return run

        sim = start_sim()
        await asyncio.sleep(3)
        hass = subprocess.Popen([sys.executable, "-m", "homeassistant", "-c", str(folder)], stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL)
        running.append(hass)
        try:
            async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=120)) as web:
                await use(web, sim, start_sim)
        finally:
            stop(running)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    asyncio.run(main(str(pathlib.Path(sys.argv[1]).resolve())))
