#!/usr/bin/env python3
"""Strict fake nmcli/bluetoothctl/pactl used only by the isolated details UI test.

State and command logs are protected by a file lock because the real adapter
queries devices in parallel. No command is delegated to an installed program.
"""
import fcntl
import json
import os
from pathlib import Path
import sys


HOME_UUID = "11111111-1111-1111-1111-111111111111"
WORK_UUID = "22222222-2222-2222-2222-222222222222"
AP_HOME = "02:00:00:00:00:01"
AP_WORK = "02:00:00:00:00:02"
AP_UNKNOWN = "02:00:00:00:00:03"
BT_CONNECTED = "02:00:00:00:10:01"
BT_DISCONNECTED = "02:00:00:00:10:02"
SPEAKERS = "alsa_output.fixture-speakers"
HEADPHONES = "bluez_output.fixture-headphones"


def escape(value):
    return str(value).replace("\\", "\\\\").replace(":", "\\:")


def output(state, program, args):
    if program == "nmcli":
        if args == ["radio", "wifi"]:
            return "enabled\n"
        if "device" in args and "wifi" in args and "list" in args:
            assert args[-2:] == ["--rescan", "no"], "An automatic scan was attempted"
            fields = args[args.index("-f") + 1].upper()
            rows = []
            for uuid, ssid, bssid, signal in [(HOME_UUID, "Home", AP_HOME, 88), (WORK_UUID, "Work", AP_WORK, 76), (None, "Unknown Secure", AP_UNKNOWN, 61)]:
                active = "yes" if state["wifi"] == uuid else "no"
                if fields == "ACTIVE,SSID":
                    values = [active, ssid]
                else:
                    assert fields == "ACTIVE,SSID,BSSID,SIGNAL,SECURITY,DEVICE", fields
                    values = [active, ssid, bssid, signal, "WPA2", "wlan0"]
                rows.append(":".join(map(escape, values)))
            return "\n".join(rows) + "\n"
        if args == ["-t", "--escape", "yes", "-f", "UUID,TYPE,NAME", "connection", "show"]:
            return f"{HOME_UUID}:802-11-wireless:Saved Home\n{WORK_UUID}:802-11-wireless:Saved Work\n"
        if args[:5] == ["-t", "--escape", "yes", "-f", "802-11-wireless.ssid,802-11-wireless.bssid,802-11-wireless-security.key-mgmt,connection.interface-name"] and args[5:8] == ["connection", "show", "uuid"]:
            assert len(args) == 9 and args[8] in (HOME_UUID, WORK_UUID), args
            ssid = "Home" if args[8] == HOME_UUID else "Work"
            return f"802-11-wireless.ssid:{ssid}\n802-11-wireless.bssid:--\n802-11-wireless-security.key-mgmt:wpa-psk\nconnection.interface-name:--\n"
        if args[:5] == ["--wait", "3", "connection", "up", "uuid"]:
            assert args == ["--wait", "3", "connection", "up", "uuid", WORK_UUID, "ifname", "wlan0", "ap", AP_WORK], args
            state["actions"].append({"program": program, "args": args})
            state["wifi"] = WORK_UUID
            return "Connection successfully activated\n"
    elif program == "bluetoothctl":
        clean = args[2:] if args[:2] in (["--timeout", "1"], ["--timeout", "3"]) else args
        if clean == ["show"]:
            return "Controller 02:00:00:00:20:01\n\tPowered: yes\n"
        if clean == ["devices"]:
            return f"Device {BT_CONNECTED} Alpha Connected\nDevice {BT_DISCONNECTED} Beta Disconnected\n"
        if len(clean) == 2 and clean[0] == "info":
            address = clean[1]
            assert address in state["bluetooth"], clean
            name = "Alpha Connected" if address == BT_CONNECTED else "Beta Disconnected"
            connected = "yes" if state["bluetooth"][address] else "no"
            return f"Device {address} (public)\n\tName: {name}\n\tAlias: {name}\n\tPaired: yes\n\tTrusted: no\n\tConnected: {connected}\n\tBattery Percentage: 0x57 (87)\n"
        if len(clean) == 2 and clean[0] in ("connect", "disconnect"):
            assert args[:2] == ["--timeout", "3"], args
            assert clean[1] in state["bluetooth"], args
            state["actions"].append({"program": program, "args": args})
            state["bluetooth"][clean[1]] = clean[0] == "connect"
            return "Connection successful\n"
    elif program == "pactl":
        if args == ["get-default-sink"]:
            return state["sink"] + "\n"
        if args == ["--format=json", "list", "sinks"]:
            return json.dumps([
                {"name": SPEAKERS, "description": "Fixture Speakers", "state": "RUNNING", "mute": False},
                {"name": HEADPHONES, "description": "Fixture Headphones", "state": "SUSPENDED", "mute": False},
            ]) + "\n"
        if args == ["get-sink-volume", "@DEFAULT_SINK@"]:
            return "Volume: mono: 32768 / 50% / -18.06 dB\n"
        if args == ["get-sink-mute", "@DEFAULT_SINK@"]:
            return "Mute: no\n"
        if args == ["set-default-sink", HEADPHONES]:
            state["actions"].append({"program": program, "args": args})
            state["sink"] = HEADPHONES
            return ""
    raise AssertionError(f"Forbidden fixture command: {program} {args!r}")


def main():
    path = Path(os.environ["WACOS_CONNECTIVITY_FIXTURE"])
    program = os.environ.get("WACOS_CONNECTIVITY_PROGRAM", Path(sys.argv[0]).name)
    args = sys.argv[1:]
    result = ""
    error = None
    with path.open("r+") as file:
        fcntl.flock(file, fcntl.LOCK_EX)
        state = json.load(file)
        state["calls"].append({"program": program, "args": args})
        try:
            result = output(state, program, args)
        except (AssertionError, KeyError, ValueError, IndexError) as failure:
            error = str(failure)
            state["forbidden"].append(error)
        file.seek(0)
        json.dump(state, file)
        file.truncate()
        file.flush()
        fcntl.flock(file, fcntl.LOCK_UN)
    if error:
        print(error, file=sys.stderr)
        raise SystemExit(2)
    print(result, end="")


if __name__ == "__main__":
    main()
