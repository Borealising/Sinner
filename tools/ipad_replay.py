#!/usr/bin/env python3
"""Opt-in private Sinner checkpoint checks. CI uses only the synthetic tests."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tempfile
import zlib

ROOT = Path(__file__).resolve().parents[1]
DISC_SIZE = 4_598_169_600
DISC_HASH = "fc4af9f66dbd14bbbf33d14c29e65eb3da10e85b1e514caccf57ded1d8362864"
BUTTONS = set("START SELECT L3 R3 UP DOWN LEFT RIGHT L1 R1 L2 R2 TRIANGLE CIRCLE CROSS SQUARE".split())
FLAGS = {"scene", "place", "battle", "prompt", "paused"}
SCENES = ("Player", "Play", "Page", "Doubt")
FRAME = re.compile(r"^SINNER-REPLAY vbl=(\d+) scene=(Player|Play|Page|Doubt) place=(\d+) "
                   r"battle=([01]) prompt=([01]) paused=([01])$", re.MULTILINE)


class Reject(Exception):
    """Only fixed messages and numeric counts may enter the report."""


def require(ok, message):
    if not ok:
        raise Reject(message)


def number(value, lo, hi):
    return type(value) is int and lo <= value <= hi


def file_size(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode), "expected a regular file")
    return info.st_size


def verify_disc(path):
    require(file_size(path) == DISC_SIZE, "incorrect disc length")
    digest = hashlib.sha256()
    with path.open("rb") as src:
        for block in iter(lambda: src.read(4 << 20), b""):
            digest.update(block)
    require(digest.hexdigest() == DISC_HASH, "expected the supported English PAL disc")


def verify_state(path):
    size = file_size(path)
    require(32 << 20 <= size <= 256 << 20, "unexpected snapshot size")
    with path.open("rb") as src:
        header = src.read(48)
        require(len(header) == 48, "truncated snapshot")
        magic, version, endian, length, ram, spr, vram, blocks, stamp, expected = struct.unpack(
            "<8sIIQIIII4sI", header)
        require((magic, version, endian, length, ram, spr, vram) ==
                (b"FFXSNAP\0", 1, 0x01020304, size, 32 << 20, 16 << 10, 4 << 20)
                and 9 <= blocks <= 15, "invalid snapshot header")
        # The player validates every block, including on older unmarked saves.
        if stamp == bytes(4) and expected == 0:
            return
        require(stamp == b"SNR1", "unsupported snapshot stamp")
        crc = 0
        for block in iter(lambda: src.read(1 << 20), b""):
            crc = zlib.crc32(block, crc)
        require(crc == expected, "corrupt snapshot")


def valid_input(key):
    if not isinstance(key, str) or not 1 <= len(key) <= 160:
        return False
    for token in key.split("+"):
        if token in BUTTONS:
            continue
        stick = re.fullmatch(r"[LR]STICK=(\d{1,3}),(\d{1,3})", token)
        if not stick or any(int(n) > 255 for n in stick.groups()):
            return False
    return True


def validate_plan(plan):
    require(type(plan) is dict and set(plan) == {"version", "cases"}
            and number(plan["version"], 1, 1), "unsupported plan")
    cases = plan["cases"]
    require(type(cases) is list and 1 <= len(cases) <= 128, "invalid case count")
    names = set()
    for case in cases:
        mandatory = {"id", "state", "start", "frames", "checks"}
        require(type(case) is dict and mandatory <= set(case) <= mandatory | {"inputs", "save_at"},
                "invalid case fields")
        name = case["id"]
        require(isinstance(name, str) and re.fullmatch(r"[a-z0-9-]{1,40}", name)
                and name not in names, "invalid or duplicate case ID")
        names.add(name)
        require(isinstance(case["state"], str) and re.fullmatch(
            r"[a-zA-Z0-9_-]{1,96}\.ffxsnap", case["state"]), "use a single local snapshot filename")
        end = case["frames"]
        require(number(case["start"], 0, 2**50) and number(end, 2, 30_000), "invalid VBlank range")
        if "save_at" in case:
            require(number(case["save_at"], 1, end - 1), "save is outside the route")
        inputs = case.get("inputs", [])
        require(type(inputs) is list and len(inputs) <= 1000, "invalid input list")
        for action in inputs:
            require(type(action) is list and len(action) == 3 and number(action[0], 1, end)
                    and valid_input(action[1]) and number(action[2], 1, end - action[0] + 1),
                    "invalid input")
        checks = case["checks"]
        require(type(checks) is list and 1 <= len(checks) <= 1000, "missing assertions")
        for check in checks:
            require(type(check) is dict and "at" in check and len(check) >= 2
                    and set(check) <= FLAGS | {"at"}, "invalid assertion")
            require(number(check["at"], 1, end), "assertion outside the route")
            for k, v in check.items():
                if k == "scene":
                    require(v in SCENES, "unknown scene")
                elif k == "place":
                    require(number(v, 0, 65535), "invalid place")
                elif k != "at":
                    require(type(v) is bool, "expected a boolean")
    return cases


def check_run(log, start, frames, checks, actions):
    require(not re.search(r"panicked|SNAPSHOT-(?:LOAD|SAVE) (?:failed|error)|PLAY-SAVE error|"
                          r"PAD-SCRIPT line .* ignored|ISO unreadable|device lost|out of memory|^FATAL\b",
                          log, re.IGNORECASE | re.MULTILINE), "runtime error")
    loads = re.findall(r"^SNAPSHOT-LOAD resumed pc=0x[0-9a-fA-F]+ vbl=(\d+)$", log, re.MULTILINE)
    require(loads == [str(start)], "wrong checkpoint or failed resume")
    if actions:
        require(re.findall(r"^PAD-SCRIPT (\d+) entry\(ies\) loaded", log, re.MULTILINE)
                == [str(len(actions))], "script not loaded")
    last = re.findall(r"^PLAY latest stats vbl=(\d+)\b", log, re.MULTILINE)
    require(len(last) == 1 and int(last[0]) >= start + frames, "incomplete replay")
    require(re.findall(r"^calls=\d+ syscalls=\d+ not implemented=(\d+)\b", log, re.MULTILINE) == ["0"],
            "missing or unsupported runtime calls")
    samples = {}
    previous = None
    for vbl, scene, place, battle, prompt, paused in FRAME.findall(log):
        offset = int(vbl) - start
        require(previous is None or offset == previous + 1, "duplicate or missing frame")
        previous = offset
        samples[offset] = {"scene": scene, "place": int(place), "battle": battle == "1",
                           "prompt": prompt == "1", "paused": paused == "1"}
    require(previous == int(last[0]) - start and 1 in samples and frames in samples,
            "missing replay trace or early stop")
    for index, check in enumerate(checks, 1):
        row = samples[check["at"]]
        for field, expected in check.items():
            if field != "at" and row[field] != expected:
                raise Reject(f"assertion {index} failed for {field} at +{check['at']}")
    return len(checks)


def copy_card(source, dest):
    dest.mkdir()
    if source is None:
        return
    require(stat.S_ISDIR(source.lstat().st_mode), "expected a card directory")
    size = 0
    for item in source.rglob("*"):
        target = dest / item.relative_to(source)
        mode = item.lstat().st_mode
        if stat.S_ISDIR(mode):
            target.mkdir()
        else:
            size += file_size(item)  # Reject links, sockets and named pipes.
            require(size <= 64 << 20, "unexpected card size")
            shutil.copyfile(item, target)


def execute(player, folder, environment, timeout):
    # Discard raw logs, including paths and memory addresses, with the run.
    with tempfile.TemporaryFile(dir=folder) as output:
        proc = subprocess.Popen([str(player)], cwd=folder, env=environment, stdin=subprocess.DEVNULL,
                                stdout=output, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            status = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait()
            raise Reject("timeout") from None
        require(status == 0, f"player exited with status {status}")
        require(output.tell() <= 32 << 20, "oversized player log")
        output.seek(0)
        return output.read().decode("utf-8", "replace")


def run_case(case, folder, *, player, disc, source, card, timeout):
    states = folder / "states"
    states.mkdir()
    state = states / "state_1.ffxsnap"
    original = source / case["state"]
    require(32 << 20 <= file_size(original) <= 256 << 20, "unexpected snapshot size")
    shutil.copyfile(original, state)
    verify_state(state)
    copy_card(card, folder / "memcard0")
    settings = folder / "settings.txt"
    settings.write_text("resolution=832\nframe_rate=60\nmod_detailed=1\nmod_skip=0\nmod_speed=100\n"
                        "widescreen=1\nwide_ten=1\nexpand_y=1\nlanguage=2\ncheck_updates=0\n"
                        "volume=0\nmusic=0\neffects=0\nvoices=0\n", encoding="utf-8")
    start, frames = case["start"], case["frames"]
    actions = case.get("inputs", [])
    env = dict(PATH=os.environ.get("PATH", os.defpath), HOME=str(folder), TMPDIR=str(folder),
               XDG_DATA_HOME=str(folder), XDG_CONFIG_HOME=str(folder), XDG_CACHE_HOME=str(folder),
               LANG="C", SDL_AUDIODRIVER="dummy", SINNER_REPLAY="1", FFX_PLAY_NOSDL="1",
               FFX_DETERMINISTIC="1",
               FFX_ISO=str(disc), FFX_DATA_DIR=str(folder), FFX_STATES=str(states),
               FFX_MC_DIR=str(folder / "memcard0"), FFX_SETTINGS=str(settings),
               FFX_SNAPSHOT_LOAD=str(state), FFX_PLAY_MAX_VBL=str(frames))
    if actions:
        script = folder / "inputs.txt"
        script.write_text("".join(f"{start+at} {buttons} {duration}\n"
                                  for at, buttons, duration in actions), encoding="ascii")
        env["FFX_PAD_SCRIPT"] = str(script)
    if "save_at" in case:
        saved = states / "state_2.ffxsnap"
        checkpoint = start + case["save_at"]
        env["FFX_SNAPSHOT_SAVE"] = f"{checkpoint},{saved}"
    log = execute(player, folder, env, timeout)
    done = check_run(log, start, frames, case["checks"], actions)
    if "save_at" in case:
        verify_state(saved)
        del env["FFX_SNAPSHOT_SAVE"]
        env.pop("FFX_PAD_SCRIPT", None)
        env.update(FFX_SNAPSHOT_LOAD=str(saved), FFX_PLAY_MAX_VBL="12")
        check_run(execute(player, folder, env, timeout), checkpoint, 12, [], [])
    return done


def run_suite(plan, *, player, disc, source, card=None, timeout=90):
    cases = validate_plan(plan)
    require(player.is_file() and os.access(player, os.X_OK), "player is unavailable")
    verify_disc(disc)
    results = []
    for case in cases:
        row = {"id": case["id"], "passed": False}
        try:
            with tempfile.TemporaryDirectory(prefix="sinner-replay-") as tmp:
                count = run_case(case, Path(tmp).resolve(), player=player, disc=disc, source=source,
                                 card=card, timeout=timeout)
            row.update(passed=True, checks=count, frames=case["frames"], reload="save_at" in case)
        except Reject as error:
            row["error"] = str(error)
        except OSError:
            row["error"] = "file or player unavailable"
        results.append(row)
    return {"passed": all(r["passed"] for r in results), "results": results}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suite", type=Path, required=True, help="private plan beside its .ffxsnap copies")
    parser.add_argument("--player", type=Path, required=True, help="trusted portable ffx-play with replay-checks")
    parser.add_argument("--iso", type=Path, required=True, help="your own English PAL SCES_504.90 image")
    parser.add_argument("--card", type=Path, help="optional source to copy for every case")
    parser.add_argument("--timeout", type=int, default=90, help="seconds per launch")
    args = parser.parse_args(argv)
    try:
        require(os.name == "posix", "use a POSIX host")
        require(1 <= args.timeout <= 1800, "invalid timeout")
        for private in (args.suite, args.iso, args.card):
            if private is not None:
                require(not private.resolve().is_relative_to(ROOT), "keep private fixtures outside the checkout")
        require(file_size(args.suite) <= 1 << 20, "oversized plan")
        plan = json.loads(args.suite.read_text(encoding="utf-8"))
        result = run_suite(plan, player=args.player.resolve(), source=args.suite.resolve().parent,
                           disc=args.iso.absolute(), card=args.card.absolute() if args.card else None,
                           timeout=args.timeout)
    except Reject as error:
        result = {"passed": False, "error": str(error)}
    except (OSError, ValueError, RecursionError, RuntimeError):
        result = {"passed": False, "error": "could not read private inputs"}
    print(json.dumps(result, sort_keys=True))
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
