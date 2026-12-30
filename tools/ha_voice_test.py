#!/usr/bin/env python3
"""From being found on the network to a spoken command: the simulator with a real Home Assistant.

Run on Linux, in the environment from tools/ha_full_test.py with the package `wyoming` added, and in a network
of its own, so that nothing is announced to, or found on, the real one:

  unshare -rn sh -c 'ip link set lo up multicast on; ip route add default dev lo;
    exec ha/bin/python tools/ha_voice_test.py E5-SIM MODEL.json WAKE.wav SOUNDS STT-PYTHON STT-MODEL'

MODEL.json   a microWakeWord model
WAKE.wav     its wake word, 16 kHz, one channel
SOUNDS       a folder with on.wav and time.wav: "turn on the kitchen light", "what time is it"
STT-PYTHON   Python with wyoming-faster-whisper, and STT-MODEL, the folder of a model for it

Everything runs on this computer. Speech is recognised by a real recogniser. Home Assistant insists on speech
output even for a device without a speaker, so a stand-in that answers with silence is part of this script.
"""

import array
import asyncio
import pathlib
import subprocess
import sys
import tempfile
import wave

import aiohttp
from wyoming.audio import AudioChunk, AudioStart, AudioStop
from wyoming.info import Attribution, Describe, Info, TtsProgram, TtsVoice
from wyoming.server import AsyncEventHandler, AsyncServer
from wyoming.tts import Synthesize

from ha_full_test import CONFIG, HOST, check, login, start, stop, until

LIGHT = """
zeroconf:
assist_pipeline:
input_boolean:
  lamp:
template:
  - light:
      - name: Kitchen light
        unique_id: kitchen
        state: "{{ is_state('input_boolean.lamp', 'on') }}"
        turn_on: {action: input_boolean.turn_on, target: {entity_id: input_boolean.lamp}}
        turn_off: {action: input_boolean.turn_off, target: {entity_id: input_boolean.lamp}}
"""
STT_PORT = 16300
TTS_PORT = 16301


class Silence(AsyncEventHandler):
    """Speech output that says nothing."""

    async def handle_event(self, event):
        about = {"attribution": Attribution(name="test", url=""), "installed": True, "version": "0", "description": ""}
        if Describe.is_type(event.type):
            voice = TtsVoice(name="silence", languages=["en"], **about)
            await self.write_event(Info(tts=[TtsProgram(name="silence", voices=[voice], **about)]).event())
        elif Synthesize.is_type(event.type):
            how = {"rate": 16_000, "width": 2, "channels": 1}
            await self.write_event(AudioStart(**how).event())
            await self.write_event(AudioChunk(audio=bytes(3200), **how).event())
            await self.write_event(AudioStop().event())
        return True


def trim(sound):
    """Cuts the quiet from both ends: a long pause after the wake word would count as having said nothing."""
    samples = array.array("h", sound)
    blocks = [max(map(abs, samples[i:i + 320])) for i in range(0, len(samples) - 319, 320)]
    loud = [i for i, peak in enumerate(blocks) if peak > max(blocks) / 8]
    return samples[loud[0] * 320:(loud[-1] + 1) * 320].tobytes()


def join(folder, name, *parts):
    """Puts recordings one after another, with quiet around them, as a person would speak."""
    sound = bytes(16_000)
    for part in parts:
        with wave.open(str(part)) as f:
            if (f.getframerate(), f.getnchannels(), f.getsampwidth()) != (16_000, 1, 2):
                sys.exit(f"{part}: needs 16 kHz, one channel, 16 bits")
            sound += trim(f.readframes(f.getnframes())) + bytes(9_600)
    path = folder / name
    with wave.open(str(path), "wb") as f:
        f.setparams((1, 2, 16_000, 0, "NONE", ""))
        f.writeframes(sound)
    return path


async def use(web, sim, start_stt, running, sounds):
    token, call = await login(web)
    ws = await web.ws_connect(f"{HOST}/api/websocket")
    await ws.receive_json()
    await ws.send_json({"type": "auth", "access_token": token})
    check("signed in", (await ws.receive_json())["type"] == "auth_ok")
    number = 0

    async def ask(kind, **more):
        nonlocal number
        number += 1
        await ws.send_json({"id": number, "type": kind, **more})
        while True:
            reply = await ws.receive_json()
            if reply["id"] == number and reply["type"] == "result":
                return reply

    # Discovery: nobody types an address.
    async def discovered():
        flows = (await ask("config_entries/flow/progress"))["result"]
        return next((f for f in flows if f["handler"] == "esphome" and f["context"]["source"] == "zeroconf"), None)
    flow = await until(discovered, 60)
    check("found by itself", bool(flow), str(flow and flow["context"].get("title_placeholders")))
    path = f"/api/config/config_entries/flow/{flow['flow_id']}"
    _, step = await call("POST", path, {})
    check("still asks for the key", step.get("step_id") == "encryption_key", str(step.get("step_id")))
    _, step = await call("POST", path, {"noise_psk": sim("key").split()[1]})
    check("clock added", step.get("type") == "create_entry", str(step.get("title") or step))

    async def state(name):
        status, s = await call("GET", f"/api/states/{name}")
        return s["state"] if status == 200 else None

    async def becomes(name, value, seconds=20):
        async def test():
            return await state(name) == value
        return bool(await until(test, seconds))

    # A real speech recogniser, and an assistant that uses it.
    for name, port in {"speech recogniser": STT_PORT, "stand-in for speech output": TTS_PORT}.items():
        _, step = await call("POST", "/api/config/config_entries/flow", {"handler": "wyoming"})
        where = {"host": "127.0.0.1", "port": port}
        _, step = await call("POST", f"/api/config/config_entries/flow/{step['flow_id']}", where)
        check(f"{name} added", step.get("type") == "create_entry", str(step.get("title") or step))

    async def find(kind):
        _, all_states = await call("GET", "/api/states")
        return next((s["entity_id"] for s in all_states if s["entity_id"].startswith(kind + ".")), None)
    stt, clock = await until(lambda: find("stt")), await until(lambda: find("assist_satellite"))
    tts = await until(lambda: find("tts"))
    nothing = dict.fromkeys(["tts_language", "tts_voice", "wake_word_entity", "wake_word_id"])
    settings = {"name": "Test", "language": "en", "stt_engine": stt, "stt_language": "en", "conversation_language": "en",
                "conversation_engine": "conversation.home_assistant", **nothing}
    made = await ask("assist_pipeline/pipeline/create", tts_engine=None, **settings)
    check("assistant set up", made["success"], str(made.get("error", "")))
    pipeline = made["result"]["id"]
    await ask("assist_pipeline/pipeline/set_preferred", pipeline_id=pipeline)
    light = "light.kitchen_light"
    check("a light to switch", await becomes(light, "off"), str(await state(light)))

    # The wake word as Home Assistant sees it.
    async def words(active):
        async def test():
            got = (await ask("assist_satellite/get_configuration", entity_id=clock))["result"]
            return got["available_wake_words"] and got["active_wake_words"] == active and got
        return await until(test, 10)
    found = await words([])
    check("wake word is known and off", bool(found), str(found and found["available_wake_words"]))
    word = found["available_wake_words"][0]["id"]
    await ask("assist_satellite/set_wake_words", entity_id=clock, wake_word_ids=[word])
    await asyncio.sleep(1)
    check("Home Assistant cannot switch it on", sim("expect nowake") == "ok")

    async def silent(what, sound, seconds=9):
        """Plays something and watches that Home Assistant hears nothing of it."""
        sim(f"say {sound}")
        for _ in range(seconds * 4):
            await asyncio.sleep(0.25)
            if sim("expect deaf") != "ok" or await state(clock) != "idle":
                check(what, False)
        check(what, await state(light) == "off")

    await silent("switched off: nothing leaves the clock", sounds["command"])
    sim("wake on")
    await silent("no wake word: nothing leaves the clock", sounds["plain"])
    sim("mute on")
    await silent("muted: nothing leaves the clock", sounds["command"])
    sim("mute broken")
    await silent("mute unreadable: nothing leaves the clock", sounds["command"])
    sim("mute off")

    async def shown():
        return sim("expect message") == "ok"

    async def quiet():
        return sim("expect deaf") == "ok"

    async def gone():
        return sim("expect nomessage") == "ok"

    async def last_run():
        """What Home Assistant made of the last conversation, for the report of a failure."""
        runs = (await ask("assist_pipeline/pipeline_debug/list", pipeline_id=pipeline))["result"]["pipeline_runs"]
        if not runs:
            return "Home Assistant was never asked"
        run = await ask("assist_pipeline/pipeline_debug/get", pipeline_id=pipeline, pipeline_run_id=runs[-1]["pipeline_run_id"])
        return "\n".join(f"{e['timestamp']} {e['type']} {str(e['data'])[:300]}" for e in run["result"]["events"])

    # Without speech output Home Assistant refuses at once. The person must be told, and the microphone closed.
    sim(f"say {sounds['command']}")
    check("assistant without speech output: reported", bool(await until(shown, 20)) and await quiet())
    changed = await ask("assist_pipeline/pipeline/update", pipeline_id=pipeline, **settings | {
        "tts_engine": tts, "tts_language": "en"})
    check("speech output chosen", changed["success"], str(changed.get("error", "")))
    await until(gone, 60)

    sim(f"say {sounds['command']}")
    done = await becomes(light, "on", 40)
    check("spoken command switches the light on", done, "" if done else await last_run())
    check("the answer is shown", bool(await until(shown, 10)))
    check("the microphone is closed again", bool(await until(quiet, 5)))
    check("Home Assistant is ready again", await becomes(clock, "idle"))
    await until(gone, 60)
    sim(f"say {sounds['question']}")
    done = await until(shown, 40)
    run = await last_run()
    done = done and "what time is it" in run.lower() and "intent-end" in run
    check("spoken question is answered", done, "" if done else run)
    await becomes(clock, "idle")
    await until(gone, 60)

    status, _ = await call("POST", "/api/services/assist_satellite/announce", {
        "entity_id": clock, "message": "Dinner", "media_id": "http://127.0.0.1/none.wav", "preannounce": False})
    check("announcement shown as text", status == 200 and await shown() and await quiet(), f"HTTP {status}")
    await until(gone, 60)

    # Things that break in the middle.
    running["stt"].kill()
    running["stt"].wait()
    sim(f"say {sounds['command']}")
    check("recogniser gone: reported", bool(await until(shown, 40)))
    check("recogniser gone: microphone closed", bool(await until(quiet, 20)))
    await start_stt()
    await until(gone, 60)
    await becomes(clock, "idle")
    await call("POST", "/api/services/light/turn_off", {"entity_id": light})
    sim(f"say {sounds['command']}")
    check("recogniser back: works again", await becomes(light, "on", 60))
    await until(gone, 60)
    await becomes(clock, "idle")

    sim("wake on")
    await ask("assist_satellite/set_wake_words", entity_id=clock, wake_word_ids=[])

    async def off():
        return sim("expect nowake") == "ok"
    check("Home Assistant can switch it off", bool(await until(off, 10)))
    sim("press action")

    async def listening():
        return sim("expect listening") == "ok"
    check("the button still works", bool(await until(listening, 5)))
    running["hass"].kill()
    check("Home Assistant gone: microphone closed", bool(await until(quiet, 15)))


async def main(program, model, wake, folder_of_sounds, stt_python, stt_model):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        folder = pathlib.Path(folder)
        (folder / "configuration.yaml").write_text(CONFIG + LIGHT)
        given = pathlib.Path(folder_of_sounds)
        sounds = {
            "command": join(folder, "a.wav", wake, given / "on.wav"),
            "question": join(folder, "b.wav", wake, given / "time.wav"),
            "plain": join(folder, "c.wav", given / "on.wav"),
        }
        running = {}

        async def start_stt():
            running["stt"] = subprocess.Popen(
                [stt_python, "-m", "wyoming_faster_whisper", "--uri", f"tcp://127.0.0.1:{STT_PORT}", "--model", stt_model,
                 "--data-dir", str(folder), "--language", "en", "--stt-library", "faster-whisper", "--local-files-only"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

            async def ready():
                try:
                    _, writer = await asyncio.open_connection("127.0.0.1", STT_PORT)
                    writer.close()
                    return True
                except OSError:
                    return False
            check("speech recogniser runs", bool(await until(ready, 60)))

        try:
            await start_stt()
            speech = AsyncServer.from_uri(f"tcp://127.0.0.1:{TTS_PORT}")
            await speech.start(Silence)
            running["sim"], sim = start(program, folder, "--announce", "--wake-word", model)
            # The clock announces itself for about two seconds. Only afterwards does Home Assistant start, so that it
            # has to ask and the clock has to answer. Otherwise finding it would depend on luck.
            await asyncio.sleep(6)
            running["hass"] = subprocess.Popen([sys.executable, "-m", "homeassistant", "-c", str(folder)],
                                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=120)) as web:
                await use(web, sim, start_stt, running, sounds)
            await speech.stop()
        finally:
            stop(running.values())


if __name__ == "__main__":
    if len(sys.argv) != 7:
        sys.exit(__doc__)
    asyncio.run(main(*sys.argv[1:]))
