#!/usr/bin/env python3
"""Two ntgcalls peers on this machine call each other, without Telegram.

The caller sends a microphone (or a test tone), the callee writes what it
receives to a raw PCM file, and the script prints how loud that was: a way
to check the audio path of vimgram's calls without a second phone.

    scripts/call-loopback.py [--source mic|tone] [--mic NAME] [--seconds N]
                             [--version 8.0.0] [--slot microphone|speaker]

Load order matters as in vimgram: GStreamer's GLib first, then ntgcalls
with RTLD_DEEPBIND (see src/ntgcalls.rs).
"""
import argparse
import array
import ctypes as C
import json
import math
import os
import queue
import tempfile
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LIB = os.path.join(ROOT, "vendor/ntgcalls/lib/libntgcalls.so")

DEVICE, FILE = 4, 1
CAPTURE, PLAYBACK = 0, 1
STATES = ["connecting", "connected", "failed", "timeout", "closed"]


class Audio(C.Structure):
    _fields_ = [("media_source", C.c_int), ("sample_rate", C.c_uint32), ("channel_count", C.c_uint8),
                ("input", C.c_char_p), ("keep_open", C.c_bool)]


class Media(C.Structure):
    _fields_ = [("microphone", C.POINTER(Audio)), ("speaker", C.POINTER(Audio)),
                ("camera", C.c_void_p), ("screen", C.c_void_p)]


class Dev(C.Structure):
    _fields_ = [("name", C.c_char_p), ("metadata", C.c_char_p)]


class Devs(C.Structure):
    _fields_ = [(k, v) for n in ("mic", "spk", "cam", "scr") for k, v in ((n, C.POINTER(Dev)), (n + "_len", C.c_size_t))]


class Conn(C.Structure):
    _fields_ = [("state", C.c_int), ("kind", C.c_int)]


class Entry(C.Structure):
    _fields_ = [("key", C.c_int64), ("playback", C.c_int), ("capture", C.c_int)]


SIGNAL = C.CFUNCTYPE(None, C.c_void_p, C.c_int64, C.POINTER(C.c_uint8), C.c_size_t, C.c_void_p)
CONN = C.CFUNCTYPE(None, C.c_void_p, C.c_int64, Conn, C.c_void_p)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--source", choices=["mic", "tone"], default="tone")
    ap.add_argument("--mic", help="part of the microphone's name")
    ap.add_argument("--seconds", type=float, default=6)
    ap.add_argument("--version", default="8.0.0")
    ap.add_argument("--slot", choices=["microphone", "speaker"], default="microphone",
                    help="playback slot the callee writes the file from")
    args = ap.parse_args()

    C.CDLL("libgstreamer-1.0.so.0", mode=C.RTLD_GLOBAL).gst_init(None, None)
    lib = C.CDLL(LIB, mode=os.RTLD_NOW | os.RTLD_LOCAL | os.RTLD_DEEPBIND)
    lib.ntg_instance_create.restype = C.c_void_p
    lib.ntg_last_error.restype = C.c_char_p

    def ok(code, what):
        if code != 0:
            raise SystemExit(f"{what}: {code} {lib.ntg_last_error().decode(errors='replace')}")

    work = tempfile.mkdtemp(prefix="vimgram-loopback-")
    out_path = os.path.join(work, "received.raw")
    rate, channels = 48000, 2

    if args.source == "mic":
        devs = Devs()
        ok(lib.ntg_get_media_devices(C.byref(devs)), "devices")
        mics = [(devs.mic[i].name.decode(), devs.mic[i].metadata.decode()) for i in range(devs.mic_len)]
        wanted = [m for m in mics if args.mic and args.mic.lower() in m[0].lower()]
        mic = (wanted or [m for m in mics if not json.loads(m[1])["id"].endswith(".monitor")])[0]
        print("microphone:", mic[0])
        source = Audio(DEVICE, rate, channels, mic[1].encode(), False)
    else:
        tone = os.path.join(work, "tone.raw")
        samples = array.array("h")
        for n in range(int(rate * (args.seconds + 4))):
            v = int(8000 * math.sin(2 * math.pi * 440 * n / rate))
            samples.extend([v] * channels)
        with open(tone, "wb") as f:
            samples.tofile(f)
        source = Audio(FILE, rate, channels, tone.encode(), False)
    sink = Audio(FILE, rate, channels, out_path.encode(), False)

    key = os.urandom(256)
    peers = {}
    inbox = queue.Queue()

    def on_signal(handle, chat, data, size, _):
        inbox.put((handle, bytes(data[:size])))

    def on_conn(handle, chat, info, _):
        name = "caller" if handle == peers.get("caller") else "callee"
        print(f"{name}: {STATES[info.state] if info.state < len(STATES) else info.state}")

    keep = [SIGNAL(on_signal), CONN(on_conn)]
    for name, outgoing in (("caller", True), ("callee", False)):
        h = lib.ntg_instance_create()
        peers[name] = h
        ok(lib.ntg_on_signaling_data_callback(C.c_void_p(h), keep[0], None), "signal callback")
        ok(lib.ntg_on_connection_change_callback(C.c_void_p(h), keep[1], None), "connection callback")
        ok(lib.ntg_create_p2p_call(C.c_void_p(h), C.c_int64(1)), "create")
        if outgoing:
            ok(lib.ntg_set_stream_sources(C.c_void_p(h), C.c_int64(1), CAPTURE,
                                          Media(C.pointer(source), None, None, None)), "capture")
        else:
            slot = Media(C.pointer(sink), None, None, None) if args.slot == "microphone" \
                else Media(None, C.pointer(sink), None, None)
            ok(lib.ntg_set_stream_sources(C.c_void_p(h), C.c_int64(1), PLAYBACK, slot), "playback")
        ok(lib.ntg_skip_exchange(C.c_void_p(h), C.c_int64(1), key, len(key), outgoing), "skip exchange")

    versions = (C.c_char_p * 1)(args.version.encode())
    for name in ("callee", "caller"):
        ok(lib.ntg_connect_p2p(C.c_void_p(peers[name]), C.c_int64(1), None, 0, versions, 1, True, None), "connect " + name)

    other = {peers["caller"]: peers["callee"], peers["callee"]: peers["caller"]}
    stop = time.time() + args.seconds + 5
    status_at = time.time() + args.seconds

    def relay():
        while time.time() < stop:
            try:
                handle, data = inbox.get(timeout=0.1)
            except queue.Empty:
                continue
            buf = (C.c_uint8 * len(data)).from_buffer_copy(data)
            lib.ntg_send_signaling_data(C.c_void_p(other[handle]), C.c_int64(1), buf, len(data))

    threading.Thread(target=relay, daemon=True).start()
    while time.time() < status_at:
        time.sleep(0.2)
    for name, h in peers.items():
        entries, n = C.POINTER(Entry)(), C.c_size_t()
        if lib.ntg_calls(C.c_void_p(h), C.byref(entries), C.byref(n)) == 0 and n.value:
            e = entries[0]
            print(f"{name}: capture {e.capture}, playback {e.playback} (0 active, 1 paused, 2 idling)")
    for h in peers.values():
        lib.ntg_stop(C.c_void_p(h), C.c_int64(1))

    data = array.array("h")
    with open(out_path, "rb") as f:
        raw = f.read()
    data.frombytes(raw[: len(raw) // 2 * 2])
    if not data:
        print("received: nothing")
        return
    rms = math.sqrt(sum(s * s for s in data) / len(data))
    print(f"received: {len(data) / rate / channels:.1f} s, rms {rms:.0f}, peak {max(abs(s) for s in data)} ({out_path})")


if __name__ == "__main__":
    main()
