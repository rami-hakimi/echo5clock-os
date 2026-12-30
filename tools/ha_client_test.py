#!/usr/bin/env python3
"""Tests the simulator against aioesphomeapi, the client library Home Assistant itself uses.

  pip install aioesphomeapi==46.36.0
  python tools/ha_client_test.py target/release/e5-sim.exe [MODEL.json]

With a microWakeWord model, it also switches the wake word on and off on the setup page.

Starts its own simulator on this computer, with a temporary settings file, and stops only that.
"""

import asyncio
import pathlib
import queue
import re
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

import aioesphomeapi as api
from aioesphomeapi import APIClient
from aioesphomeapi.core import SocketClosedAPIError

PASSED = []


def check(name, ok, detail=""):
    print(f"{'ok  ' if ok else 'FAIL'} {name} {detail}", flush=True)
    if not ok:
        raise SystemExit(1)
    PASSED.append(name)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Simulator:
    """A headless simulator that takes commands and shows notes."""

    def __init__(self, program, state, *extra):
        self.port, self.page = free_port(), free_port()
        command = [program, "--headless", "--state", str(state), "--home-assistant", f"127.0.0.1:{self.port}",
                   "--setup-page", f"127.0.0.1:{self.page}", *extra]
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.DEVNULL, text=True, bufsize=1)
        self.answers, self.notes = queue.Queue(), []
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.process.stdout:
            if line.startswith("note "):
                self.notes.append(line.strip())
            else:
                self.answers.put(line.rstrip("\n"))

    def run(self, command):
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()
        return self.answers.get(timeout=10)

    async def until(self, command, wanted, seconds=20):
        end = time.monotonic() + seconds
        while (got := self.run(command)) and not re.match(wanted, got):
            if time.monotonic() > end:
                raise SystemExit(f"FAIL {command}: waited for {wanted}, got {got}; {self.notes[-3:]}")
            await asyncio.sleep(0.1)
        return got

    def kill(self):
        self.process.kill()
        self.process.wait()


async def connect(sim, key, **more):
    client = APIClient("127.0.0.1", sim.port, None, noise_psk=key, **more)
    end = time.monotonic() + 15
    while True:
        try:
            await client.connect(login=True)
            return client
        except (api.SocketAPIError, SocketClosedAPIError):
            if time.monotonic() > end:
                raise
            await asyncio.sleep(0.2)


async def wait_for(test, seconds=10):
    end = time.monotonic() + seconds
    while not test():
        if time.monotonic() > end:
            return False
        await asyncio.sleep(0.02)
    return True


async def main(program):
    folder = tempfile.TemporaryDirectory()
    state = pathlib.Path(folder.name) / "clock.txt"
    sim = Simulator(program, state)
    try:
        await everything(sim, state, program)
    finally:
        sim.kill()
        await asyncio.sleep(0.2)
        folder.cleanup()
    print(f"ok   {len(PASSED)} checks against aioesphomeapi")


async def everything(sim, state, program):
    await sim.until("expect online", "ok")
    key = sim.run("key").split()[1]
    client = await connect(sim, key)
    info = await client.device_info()
    check("device information", info.name == "echo5clock-sim" and info.api_encryption_supported, info.model)
    check("no speaker and no conversations from outside", info.voice_assistant_feature_flags == 1 | 4 | 16)

    # Entities, states and commands.
    entities, services = await client.list_entities_services()
    keys = {e.name: e.key for e in entities}
    check("entities and actions", len(entities) == 10 and len(services) == 4, ", ".join(keys))
    states = {}
    client.subscribe_states(lambda s: states.__setitem__(s.key, s))
    check("first states", await wait_for(lambda: len(states) == 9))
    value = lambda name: states[keys[name]].state
    client.number_command(keys["Volume"], 65)
    check("volume", await wait_for(lambda: value("Volume") == 65))
    client.number_command(keys["Volume"], 500)
    await asyncio.sleep(0.3)
    check("impossible volume refused", value("Volume") == 65)
    client.switch_command(keys["12-hour clock"], True)
    check("switch", await wait_for(lambda: value("12-hour clock") is True))

    service = {s.name: s for s in services}

    async def act(name, **data):
        return await client.execute_service(service[name], data, return_response=False)

    reply = await act("add_alarm", time="06:45", days="weekdays")
    check("alarm added", reply.success and await wait_for(lambda: "06:45" in value("Alarms")), value("Alarms"))
    reply = await act("add_alarm", time="29:99", days="weekdays")
    check("bad alarm refused with a reason", not reply.success, reply.error_message)
    check("message", (await act("show_message", message="Dinner is ready")).success)
    check("timer", (await act("start_timer", seconds=1)).success)
    check("rings", await wait_for(lambda: value("Ringing") is True))
    client.button_command(keys["Stop ringing"])
    check("stops", await wait_for(lambda: value("Ringing") is False))
    reply = await act("delete_alarm", number=1)
    check("alarm deleted", reply.success and await wait_for(lambda: value("Alarms") == "none"))

    # The mute is reported, and nothing can change it from outside.
    sim.run("mute on")
    check("mute shown", await wait_for(lambda: value("Microphone muted") is True))
    sim.run("mute broken")
    check("unreadable mute shown as unknown", await wait_for(lambda: states[keys["Microphone muted"]].missing_state))
    sim.run("mute off")
    check("no control for the mute", all("icrophone" not in e.name or isinstance(e, api.BinarySensorInfo) for e in entities))

    # Voice.
    audio, stops, starts = bytearray(), [], []

    async def on_start(*args):
        starts.append(args)
        return 0

    async def on_stop(abort):
        stops.append(abort)

    async def on_audio(data, data2=None):
        audio.extend(data)

    client.subscribe_voice_assistant(handle_start=on_start, handle_stop=on_stop, handle_audio=on_audio)
    await asyncio.sleep(0.5)
    check("no audio unasked", not audio and not starts)
    sim.run("press action")
    check("audio after the button", await wait_for(lambda: len(audio) > 32000), f"{len(audio)} bytes")
    samples = struct.unpack(f"<{len(audio) // 2}h", bytes(audio))
    check("it is the test tone", max(samples[8000:]) > 500)
    check("the clock shows it listens", sim.run("expect listening") == "ok ")
    sim.run("mute on")
    check("mute stops it", await wait_for(lambda: stops == [True]))
    await asyncio.sleep(0.2)
    heard = len(audio)
    await asyncio.sleep(0.6)
    check("nothing after the mute", len(audio) == heard and sim.run("expect deaf") == "ok ")
    sim.run("press action")
    await asyncio.sleep(0.5)
    check("muted: the button opens nothing", len(audio) == heard and len(starts) == 1)
    sim.run("mute off")
    await asyncio.sleep(0.5)
    check("unmuting alone opens nothing", len(audio) == heard)
    try:
        client.send_voice_assistant_event(api.VoiceAssistantEventType.VOICE_ASSISTANT_RUN_START, None)
        await asyncio.wait_for(client.send_voice_assistant_announcement_await_response(
            media_id="", timeout=1, text="hello", start_conversation=True), 2)
    except (api.APIConnectionError, TimeoutError):
        pass
    check("Home Assistant cannot open the microphone", len(audio) == heard and sim.run("expect deaf") == "ok ")

    sim.run("press action")
    await wait_for(lambda: len(audio) > heard + 8000)
    event = api.VoiceAssistantEventType
    client.send_voice_assistant_event(event.VOICE_ASSISTANT_STT_END, {"text": "what time is it"})
    client.send_voice_assistant_event(event.VOICE_ASSISTANT_TTS_START, {"text": "Half past nine"})
    client.send_voice_assistant_event(event.VOICE_ASSISTANT_RUN_END, None)
    await sim.until("expect deaf", "ok")
    heard = len(audio)
    await asyncio.sleep(0.4)
    check("a whole conversation", len(audio) == heard)

    # Wrong keys and no encryption.
    wrong = "A" * 42 + "E="
    try:
        await connect(sim, wrong)
        check("wrong key refused", False)
    except api.InvalidEncryptionKeyAPIError as e:
        check("wrong key refused", True, type(e).__name__)
    try:
        await APIClient("127.0.0.1", sim.port, None).connect(login=True)
        check("unencrypted refused", False)
    except api.RequiresEncryptionAPIError as e:
        check("unencrypted refused", True, type(e).__name__)
    check("the first connection is unaffected", (await client.device_info()).name == "echo5clock-sim")

    # Trouble. Each time the clock keeps running and a new connection works.
    for trouble, sign in (("link cut", "left: Finished"), ("link crash", "Link failed")):
        await asyncio.sleep(0.3)
        before = len(sim.notes)
        sim.run(trouble)
        check(f"{trouble}: noticed", await wait_for(lambda: any(sign in n for n in sim.notes[before:])), sign)
        await asyncio.sleep(1.5)
        client = await connect(sim, key)
        check(f"{trouble}: back", (await client.device_info()).name == "echo5clock-sim")
        await client.disconnect()
    sim.run("wifi off")
    await sim.until("expect offline", "ok")
    with socket.socket() as s:
        check("no link without Wi-Fi", s.connect_ex(("127.0.0.1", sim.port)) != 0)
    sim.run("wifi on")
    await sim.until("expect online", "ok", 90)

    # The setup page, as a browser would use it.
    answer = sim.run("wifi setup")
    check("setup code", bool(re.fullmatch(r"ok code [A-HJ-NP-Z2-9]{12}", answer)), "hidden")
    sim.answers.get(timeout=5)
    base = f"http://127.0.0.1:{sim.page}"

    def get(path="/", form=None):
        data = urllib.parse.urlencode(form).encode() if form else None
        try:
            with urllib.request.urlopen(base + path, data, timeout=10) as r:
                return r.status, r.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()

    status, page = await asyncio.to_thread(get)
    token = re.search(r'name=token value="(\w+)"', page)[1]
    check("setup page", status == 200 and ">Home<" in page and "Free Cafe" not in page and key in page)
    form = {"token": token, "ssid": "Home", "password": "wrong password"}
    status, page = await asyncio.to_thread(get, "/join", form)
    check("choice taken", status == 200 and "Connecting" in page)
    end = time.monotonic() + 15
    while "Wrong password" not in page and time.monotonic() < end:
        await asyncio.sleep(0.3)
        _, page = await asyncio.to_thread(get)
    check("wrong password explained", "Wrong password" in page and "wrong password<" not in page)
    status, _ = await asyncio.to_thread(get, "/join", form | {"token": "0" * 32, "password": "correct horse"})
    check("foreign form refused", status == 403)
    await asyncio.to_thread(get, "/join", form | {"password": "correct horse"})
    await sim.until("expect online", "ok")
    _, page = await asyncio.to_thread(get)
    check("setup finished", "Connected" in page and "correct horse" not in page)

    # Killed like a power cut: settings and key survive.
    sim.run("alarm 05:55 daily")
    sim.kill()
    again = Simulator(program, state)
    try:
        check("alarms survive a kill", "05:55" in again.run("alarms"))
        check("the key survives a kill", again.run("key").split()[1] == key)
        await again.until("expect online", "ok")
        client = await connect(again, key)
        check("the clock is reachable again", (await client.device_info()).name == "echo5clock-sim")
        await client.disconnect()
    finally:
        again.kill()


async def wake_word(program, model):
    """Switching the wake word on the setup page."""
    with tempfile.TemporaryDirectory() as folder:
        state = pathlib.Path(folder) / "clock.txt"
        sim = Simulator(program, state, "--wake-word", model)
        try:
            await sim.until("expect online", "ok")
            check("wake word: off at first", sim.run("expect nowake").startswith("ok"))
            sim.run("wifi setup")
            sim.answers.get(timeout=5)
            base = f"http://127.0.0.1:{sim.page}"

            def get(path="/", form=None):
                data = urllib.parse.urlencode(form).encode() if form else None
                try:
                    with urllib.request.urlopen(base + path, data, timeout=10) as r:
                        return r.status, r.read().decode()
                except urllib.error.HTTPError as e:
                    return e.code, e.read().decode()

            _, page = await asyncio.to_thread(get)
            check("wake word: shown as off", "<b>Off.</b>" in page and "Switch on" in page)
            form = {"token": re.search(r'name=token value="(\w+)"', page)[1], "listen": "on"}
            status, _ = await asyncio.to_thread(get, "/wake-word", form | {"token": "0" * 32})
            check("wake word: foreign form refused", status == 403 and sim.run("expect nowake").startswith("ok"))
            status, page = await asyncio.to_thread(get, "/wake-word", form)
            check("wake word: switched on", status == 200 and "<b>On.</b>" in page)
            await sim.until("expect wake", "ok")
            status, page = await asyncio.to_thread(get, "/close", form)
            await sim.until("expect online", "ok")
            check("setup closed from the page", status == 200 and "closed" in page)
            sim.kill()
            sim = Simulator(program, state, "--wake-word", model)
            check("wake word: still on after a power cut", sim.run("expect wake").startswith("ok"))
            sim.run("wifi setup")
            sim.answers.get(timeout=5)
            base = f"http://127.0.0.1:{sim.page}"
            _, page = await asyncio.to_thread(get)
            form = {"token": re.search(r'name=token value="(\w+)"', page)[1], "listen": "off"}
            await asyncio.to_thread(get, "/wake-word", form)
            await sim.until("expect nowake", "ok")
            check("wake word: switched off", True)
        finally:
            sim.kill()


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    asyncio.run(main(str(pathlib.Path(sys.argv[1]).resolve())))
    if len(sys.argv) == 3:
        asyncio.run(wake_word(str(pathlib.Path(sys.argv[1]).resolve()), str(pathlib.Path(sys.argv[2]).resolve())))
