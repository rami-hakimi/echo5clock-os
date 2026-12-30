#!/usr/bin/env python3
"""Discovery between separate computers, and what strangers on the network can do to it.

Two computers on one network. Nothing but the made-up device "e5-discovery-test" is announced.

  computer 1, Linux:   python3 discovery_test.py clock ANNOUNCE 192.168.1.20/24
  computer 2, any:     python3 discovery_test.py look 192.168.1.30 192.168.1.20

The addresses are the computers' own; for `look`, first its own, then the other one. With --attack, `look` also
sends forged and damaged messages. Every device on the network receives them: use it only on a network of your own.

Without a second computer, five virtual ones with a network each of their own (Linux, no administrator needed):

  python3 tools/discovery_test.py rehearse ANNOUNCE

ANNOUNCE is built with: cargo build --release -p e5-net --example announce
Needs Python 3.12 or later and nothing else.
"""

import argparse
import contextlib
import os
import random
import socket
import struct
import subprocess
import sys
import time

GROUP, PORT = "224.0.0.251", 5353
NAME, KIND = "e5-discovery-test", "_e5test._tcp.local"
A, PTR, TXT, SRV, ANY = 1, 12, 16, 33, 255
PARTS = ("isolation", "attack", "conflict")
FAILED = []


def check(what, good, detail=""):
    print(f"{'ok  ' if good else 'FAIL'} {what}" + (f" ({detail})" if detail else ""), flush=True)
    if not good:
        FAILED.append(what)


# Messages. Written separately from the clock's own code, so that both would have to be wrong in the same way.

def put_name(name):
    return b"".join(bytes([len(p)]) + p.encode() for p in name.split(".")) + b"\0"


def question(name, kind, direct=False, number=7):
    return struct.pack(">6H", number, 0, 1, 0, 0, 0) + put_name(name) + struct.pack(">2H", kind, 0x8001 if direct else 1)


def reply(*records):
    """Records are (name, kind, ttl, data)."""
    out = struct.pack(">6H", 0, 0x8400, 0, len(records), 0, 0)
    for name, kind, ttl, data in records:
        out += put_name(name) + struct.pack(">2HIH", kind, 0x8001, ttl, len(data)) + data
    return out


def get_name(data, at):
    parts, after, jumps = [], None, 0
    while data[at]:
        if data[at] >= 0xC0:
            to = (data[at] & 0x3F) << 8 | data[at + 1]
            after = after or at + 2
            jumps += 1
            if jumps > 20:
                raise ValueError("loop")
            at = to
        else:
            parts.append(data[at + 1:at + 1 + data[at]].decode("ascii", "replace").lower())
            at += 1 + data[at]
    return ".".join(parts), after or at + 1


def parse(data):
    """(is a reply, names asked for, records), or None."""
    try:
        _, flags, asked, *counts = struct.unpack_from(">6H", data)
        at, names, records = 12, [], []
        for _ in range(asked):
            name, at = get_name(data, at)
            names.append(name)
            at += 4
        for _ in range(sum(counts)):
            name, at = get_name(data, at)
            kind, _, ttl, length = struct.unpack_from(">2HIH", data, at)
            at += 10
            value = data[at:at + length]
            if kind == PTR:
                value = get_name(data, at)[0]
            elif kind == SRV:
                value = (struct.unpack_from(">H", data, at + 4)[0], get_name(data, at + 6)[0])
            records.append((name, kind, ttl, value))
            at += length
        return bool(flags & 0x8000), names, records
    except (IndexError, ValueError, struct.error):
        return None


class Post:
    """One computer's access to the group."""

    def __init__(self, address, port=PORT):
        self.address = address
        self.socket = s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        # As on Windows: to the group with the right interface, from the right address.
        s.bind(("" if port else address, port))
        if port:
            s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP,
                         socket.inet_aton(GROUP) + socket.inet_aton(address))
        s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton(address))
        s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 255)

    def send(self, data, to=GROUP):
        self.socket.sendto(data, (to, PORT))

    def hear(self, seconds, sender=None):
        """Messages, one by one, as they come."""
        end = time.monotonic() + seconds
        while (left := end - time.monotonic()) > 0:
            self.socket.settimeout(left)
            try:
                data, source = self.socket.recvfrom(9000)
            except TimeoutError:
                return
            except ConnectionError:  # Windows reports an unreachable receiver of an earlier message here.
                continue
            if sender in (None, source[0]) and (message := parse(data)):
                yield message

    def drain(self):
        for _ in self.hear(0.05):
            pass


def names_of(records):
    return {value.removesuffix("." + KIND) for name, kind, ttl, value in records if (name, kind) == (KIND, PTR) and ttl}


def find(address, clock, seconds=6.0):
    """Asks as a browser would, again and again. The name and the time it took, or None."""
    asker, started = Post(address, 0), time.monotonic()
    with contextlib.closing(asker.socket):
        while time.monotonic() - started < seconds:
            asker.send(question(KIND, PTR))
            for is_reply, _, records in asker.hear(0.5, clock):
                if is_reply and (names := names_of(records)):
                    return names.pop(), time.monotonic() - started, records
    return None


def current(address, clock, seconds=6.0):
    found = find(address, clock, seconds)
    return found[0] if found else None


def look(address, clock):
    found = find(address, clock, 10)
    check("found from another computer", found is not None, f"{found[1]:.2f} s" if found else "no answer")
    if not found:
        return
    name, _, records = found
    check("its name", name == NAME, name)
    facts = {(kind, value) for _, kind, _, value in records}
    check("its address and port", (A, socket.inet_aton(clock)) in facts and (SRV, (6053, f"{name}.local")) in facts)
    ear = Post(address)
    with contextlib.closing(ear.socket):
        # For everyone, from the usual port: what most programs do.
        ear.send(question(KIND, PTR))
        heard = any(m[0] and name in names_of(m[2]) for m in ear.hear(3, clock))
        check("answers the whole group", heard)


def claim(name, address):
    return reply((f"{name}.local", A, 120, socket.inet_aton(address)))


def rival(post, address, seconds, wanted):
    """Another device that says every name in question is its own. Returns the names it was asked for."""
    asked = []
    for is_reply, names, _ in post.hear(seconds):
        for name in names if not is_reply else []:
            own = name.removesuffix(".local")
            if name.count(".") == 1 and own.startswith(NAME) and wanted(own):
                asked.append(own)
                post.send(claim(own, address))
    return asked


def damaged(seed=1):
    """Broken messages: some built with care, most by chance."""
    head = struct.pack(">6H", 0, 0, 1, 0, 0, 0)
    for tail in (b"", b"\xc0\x0c", b"\xc0\x0e", b"\xc0\xff", b"\x3f", b"\x80", b"\x01a\xc0\x0c", b"\x3fa" * 40):
        yield head + tail + b"\0\x01\0\x01"
    yield b""
    yield b"\0"
    yield struct.pack(">6H", 0, 0x8400, 65535, 65535, 65535, 65535)
    yield reply((f"{NAME}.local", A, 120, b""))[:-3]
    yield reply((f"{NAME}.{KIND}", SRV, 120, b"\0"))
    yield question(KIND, PTR) + bytes(8000)
    chance = random.Random(seed)
    good = [question(KIND, PTR), question(f"{NAME}.local", ANY, True), reply((KIND, PTR, 4500, put_name(f"x.{KIND}")))]
    for n in range(5000):
        data = bytearray(good[n % 3])
        for _ in range(chance.randint(1, 5)):
            data[chance.randrange(len(data))] = chance.randrange(256)
        yield bytes(data[:chance.randint(1, len(data))])


def attack(address, clock):
    """Forged and damaged messages from a stranger on the same network."""
    post = Post(address)
    with contextlib.closing(post.socket):
        name = current(address, clock)
        time.sleep(1.2)
        post.drain()
        # One message that says the name is somebody else's.
        post.send(claim(name, address))
        heard = list(post.hear(4, clock))
        check("one forged claim does not take the name", current(address, clock) == name, str(current(address, clock)))
        restored = any(r[:2] == (f"{name}.local", A) and r[2] and r[3] == socket.inet_aton(clock)
                       for m in heard if m[0] for r in m[2])
        check("a forged claim is corrected for everyone", restored)

        # A forged goodbye would remove the clock from every list.
        time.sleep(1.2)
        post.drain()
        post.send(reply((KIND, PTR, 0, put_name(f"{name}.{KIND}"))))
        back = any(m[0] and name in names_of(m[2]) for m in post.hear(3, clock))
        check("a forged goodbye is corrected for everyone", back)

        for n, data in enumerate(damaged()):
            post.send(data)
            if n % 100 == 0:
                time.sleep(0.01)
        after = current(address, clock)
        check("5000 damaged messages change nothing", after == name, str(after))

        time.sleep(1.2)
        post.drain()
        for _ in range(2000):
            post.send(question(KIND, PTR))
        answers = sum(1 for m in post.hear(3, clock) if m[0] and names_of(m[2]))
        check("2000 questions do not cause many answers", 1 <= answers <= 5, f"{answers}")



def conflict(address, clock):
    """Devices that insist on the clock's name."""
    post = Post(address)
    with contextlib.closing(post.socket):
        name = current(address, clock)
        post.drain()
        # A device that really holds the name, or claims to for as long as it is asked.
        post.send(claim(name, address))
        asked = rival(post, address, 6, lambda n: n == name)
        after = current(address, clock)
        check("a real conflict gives the clock another name", bool(asked) and after not in (None, name), str(after))

        # Somebody who wants every name. It cannot be stopped on a shared network, but must do no lasting harm.
        post.send(claim(after or name, address))
        asked = rival(post, address, 8, lambda n: True)
        check("a stranger who claims every name causes few changes", 1 <= len(set(asked)) <= 10, f"{len(set(asked))} in 8 s")
        after = current(address, clock)
        check("found again once the stranger is gone", after is not None, str(after))


# Five virtual computers.

@contextlib.contextmanager
def inside(computer):
    """Sockets opened here belong to that computer."""
    with open("/proc/self/ns/net") as home, open(f"/run/netns/{computer}") as there:
        os.setns(there.fileno(), os.CLONE_NEWNET)
        try:
            yield
        finally:
            os.setns(home.fileno(), os.CLONE_NEWNET)


def sh(*commands):
    for command in commands:
        subprocess.run(command.split(), check=True)


CLOCK, NEAR, FAR, SETUP = "192.0.2.5", "192.0.2.9", "198.51.100.9", "203.0.113.9"


def build_networks():
    """clock and near on one network; far behind a router; setup on the clock's second interface."""
    sh("mount -t tmpfs tmpfs /run", *(f"ip netns add {n}" for n in ("clock", "near", "far", "setup", "router")))
    for a, b in (("clock", "router"), ("near", "router"), ("far", "router"), ("setup", "clock")):
        sh(f"ip link add to-{b} netns {a} type veth peer name to-{a} netns {b}")
    sh("ip -n router link add home type bridge mcast_snooping 0",
       "ip -n router link set to-clock master home", "ip -n router link set to-near master home",
       f"ip -n clock addr add {CLOCK}/24 dev to-router", "ip -n clock addr add 203.0.113.5/24 dev to-setup",
       f"ip -n near addr add {NEAR}/24 dev to-router", f"ip -n far addr add {FAR}/24 dev to-router",
       f"ip -n setup addr add {SETUP}/24 dev to-clock",
       "ip -n router addr add 192.0.2.1/24 dev home", "ip -n router addr add 198.51.100.1/24 dev to-far")
    for computer, links in (("clock", "lo to-router to-setup"), ("near", "lo to-router"), ("far", "lo to-router"),
                            ("setup", "lo to-clock"), ("router", "lo home to-clock to-near to-far")):
        sh(*(f"ip -n {computer} link set {link} up" for link in links.split()))
    sh("ip -n clock route add default via 192.0.2.1", "ip -n near route add default via 192.0.2.1",
       "ip -n far route add default via 198.51.100.1")
    # A careless router: it forwards everything, forged senders included.
    for computer in ("router", "clock"):
        for key, value in (("ip_forward", 1), ("conf/all/rp_filter", 0), ("conf/default/rp_filter", 0),
                           ("conf/to-far/rp_filter", 0), ("conf/to-router/rp_filter", 0)):
            subprocess.run(["ip", "netns", "exec", computer, "sh", "-c",
                            f"[ ! -e /proc/sys/net/ipv4/{key} ] || echo {value} > /proc/sys/net/ipv4/{key}"], check=True)
    time.sleep(2)


def forged(source, target, data):
    """A UDP message with another sender's address."""
    udp = struct.pack(">4H", PORT, PORT, 8 + len(data), 0) + data
    head = struct.pack(">BBHHHBBH4s4s", 0x45, 0, 0, 0, 0, 255, socket.IPPROTO_UDP, 0,
                       socket.inet_aton(source), socket.inet_aton(target))
    return head + udp


def isolation():
    """What other networks can see and do."""
    with inside("near"):
        near = Post(NEAR)
    with inside("far"):
        far, raw = Post(FAR), socket.socket(socket.AF_INET, socket.SOCK_RAW, socket.IPPROTO_RAW)
        nothing = find(FAR, None, 3)
    check("not found from another network", nothing is None)

    # First that the way there works, so that silence means something.
    far.send(question("way.local", A), NEAR)
    raw.sendto(forged("192.0.2.77", NEAR, question("forged.local", A)), (NEAR, 0))
    seen = {n for m in near.hear(1) for n in m[1]}
    check("the router does forward, forged senders too", {"way.local", "forged.local"} <= seen, str(sorted(seen)))

    time.sleep(1.2)
    near.drain()
    far.send(question(KIND, PTR), CLOCK)
    far.send(question(KIND, PTR, True), CLOCK)
    raw.sendto(forged("192.0.2.77", CLOCK, question(KIND, PTR)), (CLOCK, 0))
    near_heard = [m for m in near.hear(2, CLOCK)]
    check("questions sent straight from another network are ignored", not near_heard, f"{len(near_heard)} answers")
    end = time.monotonic() + 5
    while time.monotonic() < end:
        for source in (FAR, "192.0.2.77"):
            raw.sendto(forged(source, CLOCK, claim(NAME, "192.0.2.77")), (CLOCK, 0))
        time.sleep(0.05)
    with inside("near"):
        name = current(NEAR, CLOCK)
    check("another network cannot take the name", name == NAME, str(name))

    # The clock's second interface, where another program on the clock listens to the group as well.
    with inside("clock"):
        other = Post("203.0.113.5")
    with inside("setup"):
        setup = Post(SETUP)
    time.sleep(1.2)
    near.drain()
    setup.send(question(KIND, PTR))
    heard = any("setup" for m in other.hear(1) if KIND in m[1])
    answers = [m for post in (near, setup) for m in post.hear(1.5) if m[0]]
    check("questions on the clock's other interface are ignored", heard and not answers, f"{len(answers)} answers")
    leaked = [m for post in (far, setup) for m in post.hear(0.2) if m[0] or any(NAME in n for n in m[1])]
    check("no message of the clock reached another network", not leaked, f"{len(leaked)}")

    # What guest networks do: every computer sees the router only.
    for state in ("on", "off"):
        sh(*(f"ip netns exec router bridge link set dev to-{n} isolated {state}" for n in ("clock", "near")))
        with inside("near"):
            found = find(NEAR, CLOCK, 4)
        if state == "on":
            check("not found on a network that separates its guests", found is None)
        else:
            check("found once they are no longer separated", found is not None)
    for post in (near, far, other, setup):
        post.socket.close()
    raw.close()


def rehearse(program, part):
    build_networks()
    with inside("near"):
        early = Post(NEAR)
    with inside("clock"):
        clock = subprocess.Popen([program, f"{CLOCK}/24"], stdin=subprocess.PIPE)
    told = {name for m in early.hear(4, CLOCK) if m[0] for name in names_of(m[2])}
    early.socket.close()
    check("tells everyone when it starts", told == {NAME})
    try:
        with inside("near"):
            look(NEAR, CLOCK)
            if part != "isolation":
                {"attack": attack, "conflict": conflict}[part](NEAR, CLOCK)
        if part == "isolation":
            isolation()
        with inside("near"):
            ear = Post(NEAR)
        check("still running", clock.poll() is None)
        clock.stdin.close()
        goodbye = any(ttl == 0 and kind == PTR for m in ear.hear(2, CLOCK) for _, kind, ttl, _ in m[2])
        check("says goodbye", goodbye and clock.wait(5) == 0)
    finally:
        clock.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    roles = parser.add_subparsers(dest="role", required=True)
    role = roles.add_parser("clock")
    role.add_argument("program")
    role.add_argument("address", help="ADDRESS/PREFIX of this computer")
    role = roles.add_parser("look")
    role.add_argument("address", help="address of this computer")
    role.add_argument("clock", help="address of the other computer")
    role.add_argument("--attack", action="store_true", help="also send forged and damaged messages")
    role = roles.add_parser("rehearse")
    role.add_argument("program")
    role.add_argument("--part", choices=PARTS, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.role == "clock":
        print("Now run `look` on the other computer. Stop with Ctrl+C.")
        clock = subprocess.Popen([args.program, args.address], stdin=subprocess.PIPE)
        with contextlib.suppress(KeyboardInterrupt):
            sys.exit(clock.wait())
        clock.stdin.close()
        clock.wait(5)
        return
    if args.role == "look":
        look(args.address, args.clock)
        if args.attack and not FAILED:
            attack(args.address, args.clock)
            conflict(args.address, args.clock)
    elif args.part:
        rehearse(args.program, args.part)
    else:
        # Each part has networks of its own, so all can run at once.
        own = ["unshare", "-rnm", sys.executable, __file__, "rehearse", args.program, "--part"]
        runs = [subprocess.Popen([*own, part], stdout=subprocess.PIPE, text=True) for part in PARTS]
        for part, run in zip(PARTS, runs):
            print(f"-- {part}\n{run.communicate()[0]}", end="")
            if run.returncode:
                FAILED.append(part)
        sys.exit(f"failed: {', '.join(FAILED)}" if FAILED else None)
    sys.exit(f"{len(FAILED)} checks failed" if FAILED else None)


if __name__ == "__main__":
    main()
