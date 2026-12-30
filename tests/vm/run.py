import json
import os
import shlex
import struct
import subprocess
import sys
import time
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from machine import SOURCE, WORK, Machine, overlay, prepare

SEATED = "loginctl list-sessions -j | jq -r '.[] | select(.seat == \"seat0\") | .user + \" \" + .class'"
GREET = "pgrep -u zestlogin -f '^/usr/bin/zestlogin greet$'"
GREETER = f"{GREET} > /dev/null && {SEATED}"
MESSAGES = "sudo journalctl -b -t zestlogin -t zestlogin-session -t zestsecrets --no-pager | grep -vE 'DEBUG|WARN smithay|MESA-EGL|Hyprland!|YY|UU|UJ' | tail -40"


START = time.monotonic()
MEMORY_OF_ONE = 3500 * 1024


def step(machine, text):
    print(f"{time.monotonic() - START:5.1f} s  {machine.name}: {text}", flush=True)


def solid(width, height, pixel):
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = (b"\0" + bytes(pixel) * width) * height
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def colour(picture, x, y):
    command = ["magick", str(picture), "-format", f"%[fx:round(255*p{{{x},{y}}}.r)] %[fx:round(255*p{{{x},{y}}}.g)] %[fx:round(255*p{{{x},{y}}}.b)]", "info:"]
    return [int(part) for part in subprocess.run(command, capture_output=True, check=True, text=True).stdout.split()]


def close(found, wanted):
    return all(abs(one - other) < 14 for one, other in zip(found, wanted))


def greeter(machine):
    machine.wait("the login screen", GREETER, lambda output: "zestlogin greeter" in output)
    time.sleep(2)


def install_package(machine, variable):
    package = os.environ.get(variable)
    if package:
        name = f"/tmp/{variable.lower()}.pkg.tar.zst"
        machine.run(f"cat > {name}", text=Path(package).read_bytes())
        machine.run(f"sudo pacman -U --noconfirm --noprogressbar {name}")
    return package


def install(machine):
    if not install_package(machine, "ZESTLOGIN_PACKAGE"):
        for file in ("target/release/zestlogin", "target/release/zestlogin-compositor", "target/release/zestlogin-settings", "data", "pkg/stage.sh", "README.md"):
            machine.copy(SOURCE / file, f"source/{file}")
        machine.run("sudo source/pkg/stage.sh /usr && sudo systemd-sysusers zestlogin.conf && sudo systemd-tmpfiles --create zestlogin.conf && sudo systemctl daemon-reload")


def install_zestsecrets(machine):
    if not install_package(machine, "ZESTSECRETS_PACKAGE"):
        for file in ("target/release/zestsecrets", "target/release/libpam_zestsecrets.so", "zestsecrets/data", "zestsecrets/README.md", "pkg/stage-zestsecrets.sh"):
            machine.copy(SOURCE / file, f"source/{file}")
        machine.run("sudo source/pkg/stage-zestsecrets.sh /usr")


def begin(machine):
    machine.run("sudo systemctl enable zestlogin && sudo systemctl start zestlogin")
    greeter(machine)


def end_session(machine, user):
    desktop_of(machine, user)
    machine.run(f"sudo pkill -u {user} -x Hyprland; sudo pkill -u {user} -x start-hyprland || true")
    greeter(machine)


def login(machine):
    begin(machine)
    machine.picture("1-greeter")
    machine.type("apple")
    machine.press("ret")
    time.sleep(3.5)
    machine.picture("2-wrong")
    assert "tester user" not in machine.run(SEATED), "a wrong password was accepted"
    step(machine, "a wrong password is refused")

    machine.type("orange")
    machine.picture("3-typed")
    machine.press("ret")
    machine.wait("the session", SEATED, lambda output: "tester user" in output and "zestlogin" not in output)
    machine.wait("Hyprland of the user", "pgrep -u tester -x Hyprland")
    time.sleep(1.5)
    machine.picture("4-session")
    environment = machine.run("tr '\\0' '\\n' < /proc/$(pgrep -u tester -x Hyprland | head -1)/environ")
    for wanted in ("XDG_SESSION_TYPE=wayland", "XDG_CURRENT_DESKTOP=Hyprland", "HOME=/home/tester"):
        assert wanted in environment.split("\n"), f"{wanted} is missing in\n{environment}"
    assert "ZESTLOGIN" not in environment, environment
    left = machine.run("ps -u zestlogin -o cgroup=,args= | grep /session- || true")
    assert left == "", f"programs of the login screen are left:\n{left}"
    assert 'user = "tester"' in machine.run("sudo cat /var/lib/zestlogin/state/last.toml")
    step(machine, "the right password starts Hyprland")

    process = "/proc/$(pgrep -u tester -x Hyprland | head -1)"
    groups = lambda command: sorted(machine.run(command).split())
    assert groups(f"grep ^Groups: {process}/status | cut -f2") == groups("id -G tester"), "groups are missing"
    assert machine.run(f"cat {process}/loginuid") == machine.run("id -u tester")
    assert machine.run("stat -c '%U %a' /dev/tty1") == "tester 600"
    step(machine, "the session has the groups, the login id and the console of the user")

    service = "/proc/$(systemctl show -P MainPID zestlogin)/exe"
    machine.run("sudo cp /usr/bin/zestlogin /usr/bin/zestlogin.new && sudo mv /usr/bin/zestlogin.new /usr/bin/zestlogin")
    assert "deleted" in machine.run(f"sudo readlink {service}")
    end_session(machine, "tester")
    assert machine.run(f"sudo readlink {service}") == "/usr/bin/zestlogin"
    step(machine, "the login screen returns after the session, in the version that was installed meanwhile")

    machine.type("orange")
    machine.press("ret")
    machine.wait("Hyprland of the user", "pgrep -u tester -x Hyprland")
    machine.run("sudo systemctl stop zestlogin")
    machine.wait("the session to end", SEATED + "; pgrep -x Hyprland; echo done", lambda output: output == "done", 15)
    assert machine.run("systemctl show -P Result zestlogin") == "success"
    step(machine, "stopping the service ends the session")


def others(machine):
    machine.run("cat > red.png", text=solid(320, 180, (200, 20, 20)))
    machine.run("printf 'accent = \"#7fe0a0\"\\nbackground = \"#0c1a12\"\\n' > green.toml && zestlogin look --theme green.toml --background red.png")
    begin(machine)
    red, green, blue = colour(machine.picture("1-look"), 1300, 450)
    assert red > 150 and green < 60 and blue < 60, f"the background is not shown: {red} {green} {blue}"
    step(machine, "the background of the user is shown")
    machine.press("f3")
    time.sleep(0.8)
    machine.picture("2-other-user")
    machine.type("lemon")
    machine.press("ret")
    machine.wait("the session of the other user", SEATED, lambda output: "olga user" in output)
    step(machine, "another user can log in")
    end_session(machine, "olga")
    machine.picture("3-last-user")

    machine.run("sudo chmod -x /usr/lib/zestlogin/compositor && sudo systemctl restart zestlogin")
    machine.wait("the text login", "pgrep -u zestlogin -f '^zestlogin text'")
    time.sleep(1)
    machine.picture("4-text-login")
    machine.type("tester")
    machine.press("ret")
    time.sleep(1)
    machine.type("orange")
    machine.press("ret")
    machine.wait("the text session", SEATED, lambda output: "tester user" in output)
    step(machine, "a compositor that does not start gives a text login that works")


ASK = """
import json, socket, struct, subprocess, sys
ours, theirs = socket.socketpair()
subprocess.Popen(["zestlogin", "worker", "unlock"], stdin=theirs, stdout=subprocess.DEVNULL)
theirs.close()
link = ours.makefile("rwb")
def send(message):
    data = json.dumps(message).encode()
    link.write(struct.pack("=I", len(data)) + data)
    link.flush()
def receive():
    head = link.read(4)
    return json.loads(link.read(struct.unpack("=I", head)[0])) if len(head) == 4 else "nothing"
user, *passwords = sys.argv[1:]
send({"begin": {"user": user}})
news = receive()
print(json.dumps(news))
for password in passwords:
    if news == "nothing":
        break
    send({"answer": {"text": password}})
    news = receive()
    print(json.dumps(news))
"""


def layouts(machine):
    machine.run("cat > dark.png", text=solid(320, 180, (30, 60, 90)))
    machine.run("zestlogin look --background dark.png")
    configure(machine, 'layout = "tiles"\n')
    seen = {}

    def again():
        machine.run("sudo systemctl enable zestlogin && sudo systemctl reset-failed zestlogin && sudo systemctl restart zestlogin")
        greeter(machine)

    again()
    seen["everyone"] = machine.picture("1-everyone")
    for name in ("classic", "centre", "side-panel", "dock", "tiles", "corners", "big-clock"):
        machine.run(f"zestlogin look --layout {name}")
        again()
        seen[name] = machine.picture(f"2-{name}")
        assert has_panel(seen[name]), f"{name} is not shown"
    same = lambda one, other: Path(seen[one]).read_bytes() == Path(seen[other]).read_bytes()
    names = [name for name in seen if name != "everyone"]
    twins = [(one, other) for at, one in enumerate(names) for other in names[at + 1 :] if same(one, other)]
    assert not twins, f"these layouts look the same: {twins}"
    step(machine, "every layout is shown, each one different")

    machine.run("zestlogin layout corners | sed 's/^name = .*/name = \"Mine\"/' > mine.toml")
    machine.run("printf '\\n[[texts]]\\ntext = \"Workshop\"\\nsize = 60\\nplace = { width = 700, height = 90 }\\n' >> mine.toml")
    machine.run("zestlogin look --layout mine.toml --panels solid")
    again()
    machine.picture("3-mine")
    machine.type("orange")
    machine.press("ret")
    desktop_of(machine, "tester")
    time.sleep(1)
    in_session(machine, "tester", "exec zestlogin lock")
    locked(machine, "tester", True)
    time.sleep(2)
    machine.picture("4-mine-locked")
    machine.type("orange")
    machine.press("ret")
    locked(machine, "tester", False)
    step(machine, "a layout of the user logs in and unlocks")

    machine.run("echo '[password]' | sudo tee /var/lib/zestlogin/users/tester/layout.toml > /dev/null")
    end_session(machine, "tester")
    time.sleep(1)
    machine.picture("5-broken")
    machine.type("orange")
    machine.press("ret")
    desktop_of(machine, "tester")
    step(machine, "a broken layout gives way to the one for everyone and the user can log in")


def lock(machine):
    machine.run("cat > dark.png", text=solid(320, 180, (30, 60, 90)))
    machine.run("zestlogin look --background dark.png")
    configure(machine, 'monitor = "Virtual-1"\n')
    begin(machine)
    machine.type("orange")
    machine.press("ret")
    machine.wait("Hyprland of the user", "pgrep -u tester -x Hyprland")
    environment = "export XDG_RUNTIME_DIR=/run/user/$(id -u) XDG_CURRENT_DESKTOP=Hyprland DESKTOP_SESSION=hyprland; export WAYLAND_DISPLAY=$(ls $XDG_RUNTIME_DIR | grep -E '^wayland-[0-9]+$' | head -1); "
    machine.wait("the display of the session", "ls /run/user/$(id -u) | grep -E '^wayland-[0-9]+$'")
    time.sleep(2)
    is_locked = lambda: machine.run(environment + "hyprctl -i 0 locked").startswith("true")
    running = "pgrep -u tester -f '^zestlogin lock$'"
    hint = "loginctl show-user tester -p Display --value | xargs loginctl show-session -p LockedHint --value"
    assert machine.run(hint) == "no"

    def start():
        machine.run(environment + "hyprctl -i 0 dispatch 'hl.dsp.exec_cmd(\"exec zestlogin lock > $HOME/lock.log 2>&1\")'")
        machine.wait("the lock", environment + "hyprctl -i 0 locked", lambda output: output.startswith("true"), 15)
        time.sleep(2)
        assert machine.run(hint) == "yes", "logind does not know that the screen is locked"

    def opened():
        machine.wait("the session to open", environment + "hyprctl -i 0 locked", lambda output: output.startswith("false"), 10)
        machine.wait("the lock to end", f"{running}; pgrep -u tester -f '[w]orker unlock'; echo done", lambda output: output == "done", 5)
        assert machine.run(hint) == "no", "logind does not know that the screen is unlocked"

    machine.run("sudo mv /usr/lib/pam.d/zestlogin-lock /tmp")
    refused = machine.run(environment + "zestlogin lock", check=False)
    assert "zestlogin-lock" in refused and not is_locked(), refused
    machine.run("sudo mv /tmp/zestlogin-lock /usr/lib/pam.d")
    step(machine, "without the PAM file the screen is not locked and the reason is told")

    start()
    assert has_panel(machine.picture("1-locked")), "the lock screen is not shown"
    second = machine.run(environment + "zestlogin lock; echo ended with $?")
    assert "ended with 1" in second and is_locked(), second
    step(machine, "the screen is locked, and a second lock is refused")

    machine.type("apple")
    machine.press("ret")
    time.sleep(3.5)
    machine.picture("2-wrong")
    assert is_locked(), "a wrong password opens the session"
    failures = lambda: int(machine.run("sudo faillock --user tester | grep -c ' V$' || true"))
    assert failures() == 1, f"one wrong password counts as {failures()}"
    for key in ("ret", "ret", "ret", "esc"):
        machine.press(key)
    time.sleep(3)
    assert is_locked(), "no password opens the session"
    assert failures() == 1, "Enter without a password counts as a wrong password"
    machine.type("orange")
    machine.press("ret")
    opened()
    assert failures() == 0, "the wrong password is still counted"
    step(machine, "a wrong password is refused and the right one opens the session")

    two_monitors(machine)
    time.sleep(1)
    start()
    where = lambda name: [has_panel(machine.picture(f"{name}-{number}", number)) for number in (0, 1)]
    assert where("3-two") == [True, False], "the password field is not on the wanted monitor alone"
    assert close(colour(machine.picture("3-side", 1), 640, 400), (30, 60, 90)), "the second monitor is not covered"
    machine.type("ora")
    one_monitor(machine)
    time.sleep(1.5)
    two_monitors(machine)
    time.sleep(2)
    assert is_locked() and where("4-again") == [True, False], "the lock does not follow the monitors"
    assert close(colour(machine.picture("4-side", 1), 640, 400), (30, 60, 90)), "a monitor that is connected later is not covered"
    machine.type("nge")
    machine.press("ret")
    opened()
    step(machine, "monitors can come and go while the screen is locked")

    start()
    machine.run(f"kill -9 $({running})")
    time.sleep(1)
    machine.type("orange")
    machine.press("ret")
    time.sleep(2)
    assert is_locked(), "the session is open after the lock was killed"
    assert machine.run(hint) == "yes", "logind takes a killed lock for an open session"
    assert failures() == 0, "a killed lock counts as a wrong password"
    step(machine, "the session stays locked when the lock is killed")

    ask = lambda *words: machine.run(f"python3 - {' '.join(words)} 2>> refused.log", text=ASK.encode()).splitlines()
    question = '{"ask": {"secret": true, "prompt": "Password: "}}'
    answers = {words: ask(*words) for words in (("tester", "orange"), ("olga", "orange"), ("root", "orange"))}
    assert answers["tester", "orange"] == [question, '"accepted"'], answers
    assert answers["olga", "orange"] == answers["root", "orange"] == ['"nothing"'], f"the password of another user is asked: {answers}"
    assert machine.run("grep -c 'only the user of the session' refused.log") == "2"
    step(machine, "only the password of the own user opens the lock")


def restart(machine):
    begin(machine)
    before = machine.run(GREET)
    machine.run(f"sudo kill -9 {before.split()[0]}")
    machine.wait("a new login screen", GREET, lambda output: output not in ("", before))
    greeter(machine)
    step(machine, "the login screen returns after a crash")

    before = machine.run("cat /proc/sys/kernel/random/boot_id")
    machine.press("f11")
    time.sleep(0.4)
    machine.picture("1-confirm")
    machine.press("f11")
    machine.boot(before)
    uptime = machine.run("cut -d' ' -f1 /proc/uptime")
    step(machine, f"the machine is back, started {uptime} s ago")
    greeter(machine)
    machine.picture("2-after-restart")
    step(machine, "F11 twice restarts, and the login screen is shown at start")


def configure(machine, text):
    machine.run("sudo mkdir -p /etc/zestlogin && sudo tee /etc/zestlogin/config.toml > /dev/null", text=text.encode())


def difference(before, after, panel):
    command = ["magick", str(before), str(after), "-compose", "difference", "-composite", "-chop", f"{panel}x0+0+0", "-threshold", "12%", "-trim", "-format", "%w %h %X %Y %[fx:mean]", "info:"]
    width, height, x, y, mean = subprocess.run(command, capture_output=True, check=True, text=True).stdout.split()
    return (int(width), int(height), int(x), int(y)) if float(mean) > 0 and int(x) >= 0 else None


def has_panel(picture):
    command = ["magick", str(picture), "-colorspace", "gray", "-format", "%[fx:maxima]", "info:"]
    return float(subprocess.run(command, capture_output=True, check=True, text=True).stdout) > 0.8


def pointer_on(machine, head, name, **moves):
    time.sleep(3.6)
    before = [machine.picture(f"{name}-{number}-before", number) for number in (0, 1)]
    machine.move(**moves)
    time.sleep(0.4)
    after = [machine.picture(f"{name}-{number}-after", number) for number in (0, 1)]
    changed = [difference(*pair) for pair in zip(before, after, (480, 0))]
    small = [place is not None and place[0] < 80 and place[1] < 80 for place in changed]
    assert small == [number == head for number in (0, 1)], f"{name}: the pointer is not on monitor {head + 1}: {changed}"
    return changed[head]


def two_monitors(machine):
    machine.plug(1, 1280, 800)
    machine.wait("two monitors", "cat /sys/class/drm/card*-Virtual-*/status", lambda output: output.split().count("connected") == 2)


def one_monitor(machine):
    machine.plug(1, 0, 0)
    machine.wait("one monitor", "cat /sys/class/drm/card*-Virtual-*/status", lambda output: output.split().count("connected") == 1)


def monitors(machine):
    machine.run("cat > dark.png", text=solid(320, 180, (30, 60, 90)))
    machine.run("zestlogin look --background dark.png")
    configure(machine, 'monitor = "Virtual-1"\n')
    two_monitors(machine)
    begin(machine)
    main, side = machine.picture("1-main"), machine.picture("1-side", 1)
    assert has_panel(main) and not has_panel(side), "the password field is not on the monitor of the configuration"
    assert close(colour(side, 640, 400), (30, 60, 90)), f"the second monitor does not have the background: {colour(side, 640, 400)}"
    step(machine, "the password field is on the wanted monitor and the other one has the background")

    pointer_on(machine, 1, "2-right", x=3000)
    step(machine, "without an arrangement, Virtual-2 is on the right")
    machine.type("ora")
    machine.press("f4")
    time.sleep(0.8)
    assert has_panel(machine.picture("3-arrange")) and has_panel(machine.picture("3-arrange-side", 1)), "the arrangement is not shown on all monitors"
    machine.press("right")
    time.sleep(0.4)
    machine.picture("4-moved")
    machine.press("ret")
    saved = lambda wanted: machine.wait("the saved arrangement", "sudo cat /var/lib/zestlogin/state/monitors", lambda output: output == wanted, 5)
    saved("Virtual-2 Virtual-1")
    time.sleep(0.5)
    assert not has_panel(machine.picture("5-saved", 1)), "the arrangement stays on the screen"
    machine.move(x=5000)
    pointer_on(machine, 1, "6-left", x=-5000)
    step(machine, "F4, an arrow key and Enter move Virtual-2 to the left")

    machine.run("sudo systemctl restart zestlogin")
    greeter(machine)
    pointer_on(machine, 1, "7-kept", x=-5000)
    machine.press("f4")
    machine.press("up")
    machine.press("ret")
    saved("Virtual-1\nVirtual-2")
    machine.move(x=-5000, y=-5000)
    machine.move(x=400)
    pointer_on(machine, 1, "8-below", y=5000)
    step(machine, "the arrangement is kept, and a monitor can be above another one")

    one_monitor(machine)
    two_monitors(machine)
    time.sleep(2)
    side = machine.picture("9-again", 1)
    assert close(colour(side, 640, 400), (30, 60, 90)), "a monitor that is connected later stays empty"
    configure(machine, 'monitor = "Virtual-2"\n')
    machine.run("sudo systemctl restart zestlogin")
    greeter(machine)
    where = lambda name: [has_panel(machine.picture(f"{name}-{number}", number)) for number in (0, 1)]
    assert where("10-other") == [False, True], "the password field is not on the other monitor"
    machine.type("ora")
    one_monitor(machine)
    time.sleep(2)
    assert where("11-moved")[0], "the password field is lost with its monitor"
    machine.type("n")
    two_monitors(machine)
    time.sleep(2)
    assert where("12-returned") == [False, True], "the password field does not return to its monitor"
    machine.type("ge")
    machine.press("ret")
    machine.wait("the session", SEATED, lambda output: "tester user" in output and "zestlogin" not in output)
    step(machine, "monitors can come and go while the password is typed")


FILM = "color={}:size=720x400:rate=10:duration=1.5[a];color={}:size=720x400:rate=10:duration=1.5[b];[a][b]hstack"


def backgrounds(machine):
    red, green, blue, yellow = (254, 0, 0), (0, 128, 0), (0, 0, 254), (255, 255, 0)
    machine.run(
        f"ffmpeg -nostdin -loglevel error -f lavfi -i '{FILM.format('red', 'blue')}' -f lavfi -i '{FILM.format('green', 'yellow')}'"
        " -filter_complex '[0][1]concat' -pix_fmt yuv420p wide.mp4"
    )
    machine.run("zestlogin look --background wide.mp4 --fit spread")
    configure(machine, 'monitor = "Virtual-1"\n')
    two_monitors(machine)
    begin(machine)
    programs = machine.run("ps -u zestlogin -o args=")
    assert "ffmpeg" in programs, programs
    seen = set()
    for number in range(12):
        left, right = colour(machine.picture("1-left"), 1000, 850), colour(machine.picture("1-right", 1), 1100, 700)
        for name, one, other in (("first", red, blue), ("second", green, yellow)):
            if close(left, one) and close(right, other):
                seen.add(name)
        if len(seen) == 2:
            break
        time.sleep(0.45)
    assert len(seen) == 2, f"the video is not spread or does not move: {seen} {left} {right}"
    step(machine, "a video plays in a loop, spread over both monitors")

    machine.run("cat > left.png", text=solid(320, 180, (200, 20, 20)))
    machine.run("ffmpeg -nostdin -loglevel error -f lavfi -i 'color=blue:size=320x200:rate=10:duration=1' right.gif")
    machine.run("zestlogin look --monitor Virtual-1 left.png --monitor Virtual-2 right.gif && ls /var/lib/zestlogin/users/tester")
    machine.run("sudo systemctl restart zestlogin")
    greeter(machine)
    left, right = colour(machine.picture("2-left"), 1000, 850), colour(machine.picture("2-right", 1), 640, 400)
    assert close(left, (200, 20, 20)) and close(right, blue), f"the monitors do not have their own backgrounds: {left} {right}"
    step(machine, "each monitor shows its own background")

    machine.run("zestlogin look --monitor Virtual-1 left.png --monitor Virtual-2 left.png --ripples --falling snow --amount 4")
    machine.run("sudo systemctl restart zestlogin")
    greeter(machine)
    for output in (0, 1):
        one = machine.picture(f"3-snow-{output}", output).read_bytes()
        time.sleep(0.5)
        other = machine.picture(f"4-snow-{output}", output).read_bytes()
        assert one != other, f"no snow falls on monitor {output}"
    step(machine, "snow falls on both monitors")

    machine.type("orange")
    machine.press("ret")
    machine.wait("the session", SEATED, lambda output: "tester user" in output and "zestlogin" not in output)
    assert machine.run("pgrep -x ffmpeg || pgrep -x bwrap || true") == "", "the decoder is left after the login"
    step(machine, "the decoder ends with the login screen")


def settings(machine):
    configure(machine, '[monitors.Virtual-1]\nmode = "1280x1024"\nscale = 1.5\nrotation = 90\n[keyboard]\nlayout = "de"\nnum-lock = true\n')
    machine.run("echo 'tester:zebra' | sudo chpasswd")
    begin(machine)
    picture = machine.picture("1-rotated")
    size = subprocess.run(["magick", "identify", "-format", "%w %h", str(picture)], capture_output=True, check=True, text=True).stdout
    assert size == "1280 1024", f"the mode is not used: {size}"
    log = machine.run(MESSAGES)
    assert "does not have the mode" not in log, log
    machine.press("ctrl", "alt", "f2")
    machine.wait("the other console", "cat /sys/class/tty/tty0/active", lambda output: output == "tty2", 5)
    machine.press("ctrl", "alt", "f1")
    machine.wait("the first console", "cat /sys/class/tty/tty0/active", lambda output: output == "tty1", 5)
    time.sleep(1.5)
    assert has_panel(machine.picture("2-returned")), "the login screen does not return from another console"
    step(machine, "Ctrl+Alt+F2 shows another console and the login screen returns")
    assert "1" in machine.run("cat /sys/class/leds/*numlock/brightness"), "Num Lock is not switched on"
    machine.press("caps_lock")
    time.sleep(1.5)
    machine.picture("3-caps-lock")
    lights = machine.run("cat /sys/class/leds/*capslock/brightness")
    assert "1" in lights, "the light of caps lock is not switched on"
    machine.press("caps_lock")
    machine.type("yebra")
    machine.press("ret")
    machine.wait("the session", SEATED, lambda output: "tester user" in output and "zestlogin" not in output)
    step(machine, "mode, scale, rotation and keyboard layout are used")


CALL = "busctl --user --timeout=60 call org.zest.Login /org/zest/Settings1 org.zest.Settings1"


def apply(machine, changes, password=None):
    machine.run(f"{CALL} Describe > /dev/null")
    process = machine.run("busctl --user status org.zest.Login | sed -n 's/^PID=//p'")
    command = f"{CALL} Apply s {shlex.quote(json.dumps(changes))}"
    if password:
        agent = f"(sleep 2; echo {password}; sleep 4) | script -qfec 'timeout 8 pkttyagent --process {process}' /dev/null > /tmp/agent 2>&1"
        command = f"{agent} & sleep 1; {command}; code=$?; wait; exit $code"
    return machine.run(f"({command}) 2>&1 && echo done || echo failed").splitlines()


def bus(machine):
    machine.run("sudo usermod -aG wheel tester && busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig")
    two_monitors(machine)
    configure(machine, "# kept\nfont = \"Fira Sans\"\n")
    file = "cat /etc/zestlogin/config.toml"
    before = machine.run(file)
    description = json.loads(json.loads(machine.run(f"{CALL} --json=short Describe"))["data"][0])
    inside = lambda page: [group for item in page.get("items") or [] for tab in item["tabs"] for group in tab["groups"]]
    fields = {field["id"]: field for page in description["pages"] for group in page["groups"] + inside(page) for field in group["fields"]}
    assert description.get("problem") is None, description["problem"]
    assert {"own.background", "arrangement", "monitors.Virtual-1.mode", "keyboard", "clock"} <= fields.keys(), fields.keys()
    step(machine, "the settings are described on the session bus")

    changes = {"keyboard": "de", "monitors.Virtual-1.scale": "1.5"}
    *reason, end = apply(machine, changes)
    assert end == "failed" and machine.run(file) == before, reason
    print("without a password prompt:", *reason, flush=True)
    *reason, end = apply(machine, changes, "zebra")
    assert end == "failed" and machine.run(file) == before, reason
    print("with a wrong password:", *reason, flush=True)
    step(machine, "nothing changes for everyone without the password of an administrator")

    result = apply(machine, {**changes, "arrangement": [["Virtual-2", "Virtual-1"]]}, "orange")
    assert result[-1] == "done", f"{result}\n{machine.run('cat /tmp/agent')}"
    after = machine.run(file)
    assert after.startswith("# kept\n") and 'layout = "de"' in after and "scale = 1.5" in after, after
    assert machine.run("stat -c '%U %a' /etc/zestlogin/config.toml") == "root 644"
    assert machine.run("cat /var/lib/zestlogin/state/monitors") == "Virtual-2 Virtual-1"
    assert machine.run("stat -c '%U %a' /var/lib/zestlogin/state/monitors") == "zestlogin 644"
    step(machine, "an administrator changes the settings for everyone")

    refused = lambda text: machine.run(f"echo {shlex.quote(text)} | sudo zestlogin configure 2>&1 && echo open || echo refused").splitlines()[-1]
    for text in ('{"session-folders": ["/tmp"]}', '{"arrangement": [["../a"]]}', '{"keyboard": {"layout": "us\\nfont = 1"}}', "[]"):
        assert refused(text) == "refused", text
    assert machine.run(file) == after
    assert machine.run("sudo -u olga pkexec zestlogin configure < /dev/null 2>&1 && echo open || echo refused").splitlines()[-1] == "refused"
    assert machine.run("zestlogin configure < /dev/null 2>&1 && echo open || echo refused").splitlines()[-1] == "refused"
    step(machine, "other settings and other users are refused by the part that runs as root")

    machine.run("cat > /tmp/blue.png", text=solid(320, 200, (20, 40, 200)))
    assert apply(machine, {"own.background": "/tmp/blue.png"}) == ["done"]
    machine.run("echo 'tester:zebra' | sudo chpasswd")
    begin(machine)
    found = colour(machine.picture("1-own-background"), 1500, 850)
    assert found[2] > found[0] + 40, f"the background of the user is not shown: {found}"
    machine.type("yebra")
    machine.press("ret")
    machine.wait("the session", SEATED, lambda output: "tester user" in output and "zestlogin" not in output)
    step(machine, "the login screen shows the background and uses the keyboard layout")

    machine.wait("Hyprland of the user", "pgrep -u tester -x Hyprland")
    machine.wait("the display to be known", "systemctl --user show-environment | grep ^WAYLAND_DISPLAY= || true")
    result = machine.run(f"{CALL} Run s preview 2>&1 || true")
    print("a preview without a display:", result, flush=True)
    assert "Call failed" in result and "DISPLAY" in result, result
    machine.run("pkill -u tester -f '^/usr/lib/zestlogin/settings'")
    machine.run(f"{CALL} Run s preview")
    demo = "^/usr/bin/zestlogin demo$"
    assert machine.run(f"pgrep -u tester -f '{demo}' || true"), "the preview does not run"
    machine.run(f"pkill -u tester -f '{demo}'")
    step(machine, "the preview opens in the session")

    machine.wait("the settings service to end", "busctl --user status org.zest.Login > /dev/null 2>&1 && pgrep -f lib/zestlogin/settings || echo ended", lambda output: output == "ended", 40)
    machine.run(f"{CALL} Describe > /dev/null")
    step(machine, "the settings service ends without use and is started again")


def console(machine):
    package = os.environ.get("ZESTTERM_PACKAGE")
    if package:
        machine.run("cat > /tmp/zestterm.pkg.tar.zst", text=Path(package).read_bytes())
        machine.run("sudo pacman -U --noconfirm --noprogressbar /tmp/zestterm.pkg.tar.zst")
    else:
        machine.run("printf '#!/bin/bash\\nread -r line\\n' | sudo install -Dm755 /dev/stdin /usr/bin/zestterm-tty")
    configure(machine, "x11-session-folders = []\n")
    begin(machine)
    machine.press("f2")
    time.sleep(0.8)
    machine.picture("1-chosen")
    machine.type("orange")
    machine.press("ret")
    machine.wait("the session", SEATED, lambda output: "tester user" in output and "zestlogin" not in output)
    program = "pgrep -u tester -o -f '^([^ ]*/)?(bash )?([^ ]*/)?zestterm-tty$'"
    machine.wait("zestterm-tty", program)
    machine.run("sudo -u tester setsid -f sh -c 'exec cat /dev/tty1 > /tmp/overheard' < /dev/null > /dev/null 2>&1")
    machine.run("pgrep -u tester -x cat")
    time.sleep(3)
    picture = machine.picture("2-session")
    environment = machine.run(f"tr '\\0' '\\n' < /proc/$({program})/environ").split("\n")
    assert "XDG_SESSION_TYPE=tty" in environment, environment
    assert not [line for line in environment if line.startswith(("XDG_CURRENT_DESKTOP", "DESKTOP_SESSION", "ZESTLOGIN", "WAYLAND_DISPLAY"))], environment
    assert machine.run(f"readlink /proc/$({program})/fd/0") == "/dev/tty1"
    step(machine, "the console session starts on the text console")
    if package:
        machine.type("tty")
        machine.press("shift", "dot")
        machine.type("where")
        machine.press("ret")
        machine.wait("a typed command", "cat where", lambda output: output.startswith("/dev/pts/"), 5)
        machine.picture("3-typed")
        step(machine, "zestterm-tty takes the keyboard")
        machine.type("exit")
    machine.press("ret")
    greeter(machine)
    machine.picture("4-returned")
    assert machine.run("pgrep -u tester -x cat || true") == "", "a program of the last user still reads the console"
    assert 'tester = "zestterm-tty"' in machine.run("sudo cat /var/lib/zestlogin/state/last.toml")
    step(machine, "the login screen returns and has remembered the session")


SESSION = "export XDG_RUNTIME_DIR=/run/user/$(id -u) XDG_CURRENT_DESKTOP=Hyprland DESKTOP_SESSION=hyprland; export WAYLAND_DISPLAY=$(ls $XDG_RUNTIME_DIR | grep -E '^wayland-[0-9]+$' | head -1); "
SHOWN = "cat /sys/class/tty/tty0/active"


def as_user(user, command):
    return f"sudo -u {user} -H bash -c {shlex.quote(SESSION + command)}"


def in_session(machine, user, command):
    words = json.dumps(command + " >> $HOME/session.log 2>&1")
    machine.run(as_user(user, f"hyprctl -i 0 dispatch 'hl.dsp.exec_cmd({words})'"))


def desktop_of(machine, user):
    machine.wait(f"Hyprland of {user}", f"pgrep -u {user} -x Hyprland")
    machine.wait(f"the display of {user}", f"sudo ls /run/user/$(id -u {user}) | grep -E '^wayland-[0-9]+$'")
    machine.wait(f"Hyprland of {user} to answer", as_user(user, "hyprctl -i 0 locked"), lambda output: output.startswith("false"))
    time.sleep(1.5)


def locked(machine, user, wanted, seconds=15):
    word = "true" if wanted else "false"
    machine.wait(f"the lock of {user} to be {word}", as_user(user, "hyprctl -i 0 locked"), lambda output: output.startswith(word), seconds)


CONTROL = """
import json, socket, struct, sys
link = socket.socket(socket.AF_UNIX)
link.connect("/run/zestlogin/control")
link.settimeout(3)
for call in sys.argv[1:]:
    data = json.dumps(json.loads(call)).encode()
    link.sendall(struct.pack("=I", len(data)) + data)
    size = struct.unpack("=I", link.recv(4))[0]
    print(link.recv(size).decode())
"""


FLOOD = """
import json, socket, struct, time
def message(call):
    data = json.dumps(call).encode()
    return struct.pack("=I", len(data)) + data
links = []
for _ in range(8):
    link = socket.socket(socket.AF_UNIX)
    link.connect("/run/zestlogin/control")
    link.setblocking(False)
    links.append(link)
end = time.monotonic() + 40
while time.monotonic() < end:
    for number, link in enumerate(links):
        try:
            link.send(message("switch" if number % 2 else "locked") * 20)
        except BlockingIOError:
            pass
        except OSError:
            links[number] = socket.socket(socket.AF_UNIX)
            try:
                links[number].connect("/run/zestlogin/control")
            except OSError:
                pass
            links[number].setblocking(False)
"""


def wrong_passwords(machine, user):
    return int(machine.run(f"sudo faillock --user {user} | grep -c ' V$' || true"))


def endings(machine):
    machine.run("printf '[Desktop Entry]\nName=Broken\nExec=sh -c \"echo this is the reason >&2; exit 3\"\n' | sudo install -Dm644 /dev/stdin /usr/local/share/wayland-sessions/broken.desktop")
    machine.run("echo KEYMAP=de-latin1 | sudo tee /etc/vconsole.conf; echo 'tester:zebra' | sudo chpasswd")
    configure(machine, 'hidden-users = ["olga"]\n')
    begin(machine)
    before = machine.run(GREET)
    machine.type("yebra")
    machine.press("ret")
    machine.wait("a new login screen", GREET, lambda output: output not in ("", before))
    greeter(machine)
    machine.picture("1-ended")
    assert "this is the reason" in machine.run("sudo journalctl -b -t zestlogin-session --no-pager"), "the output of the session is not in the journal"
    log = machine.run(MESSAGES)
    assert "Broken has ended after 0 s (exit code 3)" in log, log
    step(machine, "a session that ends at once is told, with its output in the journal and the keyboard layout of the system")

    machine.press("f8")
    time.sleep(0.6)
    machine.type("olga")
    machine.press("ret")
    time.sleep(0.8)
    machine.picture("2-typed-user")
    machine.press("f2")
    machine.type("lemon")
    machine.press("ret")
    machine.wait("the session of the typed user", SEATED, lambda output: "olga user" in output)
    step(machine, "a user who is not shown can type the name")


def switching(machine):
    begin(machine)
    machine.type("orange")
    machine.press("ret")
    desktop_of(machine, "tester")
    in_session(machine, "tester", "zestlogin switch")
    machine.wait("another console", SHOWN, lambda output: output not in ("", "tty1"))
    greeter(machine)
    machine.picture("1-second")
    locked(machine, "tester", True)
    second = machine.run(SHOWN)
    step(machine, f"the session is locked and a login screen is on {second}")

    machine.press("esc")
    machine.wait("the first console", SHOWN, lambda output: output == "tty1", 10)
    locked(machine, "tester", True)
    machine.wait("the second login screen to end", f"{GREET} || echo none", lambda output: output == "none", 15)
    time.sleep(1)
    assert has_panel(machine.picture("2-back")), "the lock screen does not return"
    step(machine, "Escape returns to the locked session")

    machine.press("f3")
    machine.wait("another console", SHOWN, lambda output: output not in ("", "tty1"))
    greeter(machine)
    machine.press("f3")
    time.sleep(0.8)
    machine.picture("3-other-user")
    machine.type("lemon")
    machine.press("ret")
    machine.wait("the session of the other user", SEATED, lambda output: "olga user" in output and "tester user" in output)
    desktop_of(machine, "olga")
    locked(machine, "tester", True)
    environment = machine.run("sudo cat /proc/$(pgrep -u olga -x Hyprland | head -1)/environ | tr '\\0' '\\n'")
    assert f"XDG_VTNR={machine.run(SHOWN)[3:]}" in environment.split("\n"), environment
    step(machine, "two users are logged in at the same time")

    refused = machine.run("zestlogin switch 2>&1; echo ended with $?")
    assert "ended with 1" in refused, f"a session that is not shown can switch: {refused}"
    call = shlex.quote(json.dumps({"open": {"user": int(machine.run("id -u"))}}))
    for user in ("tester", "olga", "nobody"):
        machine.run(f"sudo -u {user} python3 - {call}", text=CONTROL.encode())
    time.sleep(1)
    locked(machine, "tester", True)
    step(machine, "only the login service can open a lock, and only the session that is shown can switch")
    machine.run("cat > /tmp/flood.py", text=FLOOD.encode())
    machine.run("sudo -u nobody setsid -f python3 /tmp/flood.py < /dev/null > /dev/null 2>&1")
    in_session(machine, "olga", "zestlogin switch")
    machine.wait("a third login screen", GREET)
    greeter(machine)
    locked(machine, "olga", True)
    machine.press("f3")
    time.sleep(0.8)
    machine.picture("4-return")
    machine.type("orange")
    machine.press("ret")
    machine.wait("the first console", SHOWN, lambda output: output == "tty1", 15)
    locked(machine, "tester", False)
    locked(machine, "olga", True)
    assert machine.run("pgrep -c -u tester -x Hyprland") == "1", "a second session of the same user is started"
    time.sleep(1.5)
    machine.picture("5-returned")
    assert machine.run("pgrep -u nobody -f flood.py"), "the control socket is not kept busy"
    assert [wrong_passwords(machine, user) for user in ("tester", "olga")] == [0, 0], "choosing a user counts as a wrong password"
    step(machine, "logging in again returns to the running session and opens its lock, while another user floods the service")

    other = machine.run("ps -o tty= -p $(pgrep -u olga -x Hyprland | head -1)")
    machine.run(f"sudo chvt {other[3:]}")
    machine.run("sudo pkill -u tester -x Hyprland; sudo pkill -u tester -x start-hyprland || true")
    machine.wait("the session of tester to end", "pgrep -u tester -x Hyprland || echo none", lambda output: output == "none")
    time.sleep(4)
    assert machine.run(SHOWN) == other, "a session that ends in the background takes the display"
    machine.run("sudo chvt 1")
    machine.wait("the login screen", GREET)
    time.sleep(2)
    assert has_panel(machine.picture("6-home")), "the first login screen does not return"
    assert "olga user" in machine.run(SEATED), "the session of the other user ends too"
    machine.run("sudo systemctl stop zestlogin")
    machine.wait("the sessions to end", SEATED + "; pgrep -x Hyprland; echo done", lambda output: output == "done", 25)
    assert machine.run("systemctl show -P Result zestlogin") == "success"
    step(machine, "one session can end without the other, and stopping the service ends all")


def hiding(machine):
    begin(machine)
    machine.type("orange")
    machine.press("ret")
    desktop_of(machine, "tester")
    in_session(machine, "tester", "zestlogin switch")
    machine.run(f"until [ $({SHOWN}) != tty1 ]; do sleep 0.02; done; sudo chvt 1")
    time.sleep(35)
    running = machine.run("pgrep -af '^zestlogin (text|worker (text|graphical))'")
    assert "text" not in running and "graphical --console 7" in running, f"the hidden login screen has given up: {running}"
    machine.run("sudo chvt 7")
    machine.wait("the hidden login screen", "true", lambda _: has_panel(machine.picture("1-shown")), 15)
    step(machine, "a login screen that starts on a hidden console is there when it is shown")


def automatic(machine):
    configure(machine, '[autologin]\nuser = "olga"\nsession = "hyprland"\n')
    machine.run("sudo systemctl enable zestlogin && sudo systemctl start zestlogin")
    machine.wait("the session", SEATED, lambda output: "olga user" in output)
    desktop_of(machine, "olga")
    assert machine.run(f"{GREET} || echo none") == "none"
    step(machine, "the user is logged in without a password")
    end_session(machine, "olga")
    machine.run("sudo systemctl restart zestlogin")
    greeter(machine)
    step(machine, "after logging out, the login screen is shown")
    before = machine.run("cat /proc/sys/kernel/random/boot_id")
    machine.run("sudo systemctl reboot", check=False)
    machine.boot(before)
    machine.wait("the session", SEATED, lambda output: "olga user" in output)
    step(machine, "the user is logged in again after a restart")


def fingers(machine):
    script = "#!/bin/sh\nfor turn in $(seq 600); do [ -e /tmp/finger-$PAM_USER ] && rm -f /tmp/finger-$PAM_USER && exit 0; sleep 0.1; done\nexit 1\n"
    machine.run("sudo install -m755 /dev/stdin /usr/local/bin/finger", text=script.encode())
    machine.run("sed 's|pam_fprintd.so|pam_exec.so quiet /usr/local/bin/finger|' /usr/lib/pam.d/zestlogin-fingerprint | sudo tee /etc/pam.d/zestlogin-fingerprint")
    begin(machine)
    machine.picture("1-both")
    machine.type("ora")
    machine.run("sudo -u tester touch /tmp/finger-tester")
    machine.wait("the session", SEATED, lambda output: "tester user" in output)
    desktop_of(machine, "tester")
    machine.wait("the readers to end", "pgrep -f '^zestlogin worker login' | wc -l", lambda output: output == "1", 5)
    assert wrong_passwords(machine, "tester") == 0, "a finger counts as a wrong password"
    step(machine, "a finger logs in while the password is typed")
    in_session(machine, "tester", "zestlogin lock")
    locked(machine, "tester", True)
    time.sleep(1.5)
    machine.run("touch /tmp/finger-tester")
    locked(machine, "tester", False)
    in_session(machine, "tester", "zestlogin lock")
    locked(machine, "tester", True)
    time.sleep(1.5)
    machine.type("orange")
    machine.press("ret")
    locked(machine, "tester", False)
    machine.wait("the readers to end", "pgrep -f '^zestlogin worker unlock' || echo none", lambda output: output == "none", 5)
    assert wrong_passwords(machine, "tester") == 0, "a finger counts as a wrong password"
    step(machine, "a finger or the password opens the lock")

    conversations = lambda wanted: machine.wait(f"{wanted} conversations", "pgrep -f '^zestlogin worker unlock' | wc -l", lambda output: output == wanted, 8)
    in_session(machine, "tester", "zestlogin lock")
    locked(machine, "tester", True)
    conversations("2")
    machine.run("sudo chvt 2")
    conversations("1")
    machine.run("touch /tmp/finger-tester")
    time.sleep(1.5)
    locked(machine, "tester", True)
    machine.run("rm -f /tmp/finger-tester && sudo chvt 1")
    conversations("2")
    step(machine, "a lock on a hidden console does not take a finger")


def x11(machine):
    machine.run("sudo mkdir -p /home/olga/.config/openbox && echo 'xsetroot -solid \"#c81414\"' | sudo tee /home/olga/.config/openbox/autostart && sudo chown -R olga: /home/olga/.config")
    machine.run("sudo mkdir -p /var/lib/zestlogin/state && printf 'user = \"olga\"\n[sessions]\nolga = \"x11:openbox\"\n' | sudo tee /var/lib/zestlogin/state/last.toml && sudo chown zestlogin: /var/lib/zestlogin/state/last.toml")
    begin(machine)
    machine.picture("1-chosen")
    machine.type("lemon")
    machine.press("ret")
    machine.wait("the window manager", "pgrep -u olga -x openbox")
    machine.wait("the background", "true", lambda _: close(colour(machine.picture("2-session"), 400, 400), (200, 20, 20)), 10)
    kind = machine.run("for id in $(loginctl list-sessions -j | jq -r '.[] | select(.user == \"olga\" and .seat == \"seat0\") | .session'); do loginctl show-session $id -p Type --value; done")
    assert kind == "x11", f"the kind of the session is {kind}"
    assert machine.run("ps -o user= -C Xorg") == "olga", "the X server does not run as the user"
    assert machine.run("sudo -u tester env DISPLAY=:0 xsetroot -solid black 2> /dev/null && echo open || echo refused") == "refused", "another user can draw on the display"
    step(machine, "an X11 session runs, with the server as the user and closed for others")
    machine.run("sudo pkill -x openbox")
    greeter(machine)
    assert machine.run("pgrep -x Xorg || echo none") == "none", "the X server is left"
    step(machine, "the login screen returns after the X11 session")


def seats(machine):
    begin(machine)
    card = machine.run("for card in /sys/class/drm/card?; do readlink -f $card; done | sort | tail -1")
    keyboard = machine.run("readlink -f /sys/bus/usb/devices/*-1 | head -1")
    machine.run(f"sudo loginctl attach seat1 {card} && sudo loginctl attach seat1 {keyboard} && sudo udevadm control --reload && sudo udevadm trigger")
    machine.wait("two login screens", f"{GREET} | wc -l", lambda output: output == "2", 20)
    time.sleep(3)
    assert has_panel(machine.picture("1-first")) and has_panel(machine.picture("1-second", device="second")), "a seat has no login screen"
    step(machine, "the second seat has its own login screen")
    machine.press_on("second", "f3")
    time.sleep(0.8)
    machine.press_on("second", *"lemon")
    machine.picture("2-typed", device="second")
    machine.press_on("second", "ret")
    second = "loginctl list-sessions -j | jq -r '.[] | select(.seat == \"seat1\") | .user + \" \" + .class'"
    machine.wait("the session on the second seat", second, lambda output: "olga user" in output)
    desktop_of(machine, "olga")
    assert "zestlogin greeter" in machine.run(SEATED), "the first seat is affected"
    machine.type("orange")
    machine.press("ret")
    machine.wait("the session on the first seat", SEATED, lambda output: "tester user" in output)
    step(machine, "each seat has its own session")
    machine.run("sudo pkill -u olga -x Hyprland; sudo pkill -u olga -x start-hyprland || true")
    machine.wait("the login screen of the second seat", second, lambda output: "zestlogin greeter" in output)
    assert "tester user" in machine.run(SEATED)
    step(machine, "the login screen returns on the second seat")


KEYS_OF_ORANGE = [(1136, 682), (869, 682), (709, 735), (1096, 789), (923, 735), (816, 682)]


def resting(machine):
    configure(machine, "screen-off-after = 4\n")
    begin(machine)
    power = lambda wanted: machine.wait(f"the monitor to be {wanted}", "cat /sys/class/drm/card*-Virtual-1/dpms", lambda output: output == wanted, 15)
    power("Off")
    machine.press("a")
    power("On")
    time.sleep(1)
    machine.picture("1-awake")
    machine.type("orange")
    machine.press("ret")
    machine.wait("the session", SEATED, lambda output: "tester user" in output)
    step(machine, "the monitor is switched off without use, and the key that wakes it is not typed")
    configure(machine, "")
    end_session(machine, "tester")
    machine.touch(0.02, 0.98)
    time.sleep(1)
    machine.picture("2-touched")
    for x, y in KEYS_OF_ORANGE:
        machine.touch(x / 1600, y / 900)
    time.sleep(0.5)
    machine.picture("3-typed")
    machine.touch(1286 / 1600, 842 / 900)
    machine.wait("the session", SEATED, lambda output: "tester user" in output)
    step(machine, "a touch shows the keyboard on the screen, and its keys log in")


def of(user, command):
    folder = f"/run/user/$(id -u {user})"
    return f"sudo -u {user} env XDG_RUNTIME_DIR={folder} DBUS_SESSION_BUS_ADDRESS=unix:path={folder}/bus {command}"


def olga(machine, *passwords):
    if "Olga" not in machine.run("sudo cat /var/lib/zestlogin/state/last.toml || true").title():
        machine.press("f3")
        time.sleep(0.8)
    for password in passwords:
        machine.type(password)
        machine.press("ret")
        time.sleep(0.8)
    machine.wait("the session of the other user", SEATED, lambda output: "olga user" in output)
    machine.wait("Hyprland of the other user", "pgrep -u olga -x Hyprland")


def leave(machine):
    end_session(machine, "olga")
    services_end(machine)


def services_end(machine):
    machine.wait("the services of the user to end", "pgrep -u olga || echo none", lambda output: output == "none", 30)


TYPED = """
import os, pty, select, signal, sys, time
command, *words = sys.argv[1:]
child, terminal = pty.fork()
if child == 0:
    os.execvp("sh", ["sh", "-c", command])
seen = b""
end = time.monotonic() + 30
while time.monotonic() < end:
    if not select.select([terminal], [], [], 1)[0]:
        continue
    try:
        data = os.read(terminal, 4096)
    except OSError:
        break
    os.write(1, data)
    seen += data
    if seen.endswith(b": ") and words:
        seen = b""
        time.sleep(0.3)
        os.write(terminal, words.pop(0).encode() + b"\\n")
else:
    os.kill(child, signal.SIGKILL)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(child, 0)[1]) or bool(words))
"""


def typed(machine, user, command, *words):
    machine.run("cat > /tmp/typed.py", text=TYPED.encode())
    return machine.run(of(user, f"HOME=/home/{user} python3 /tmp/typed.py {shlex.join([command, *words])}"))


PAM = """
import ctypes, sys
from ctypes import CFUNCTYPE, POINTER, Structure, byref, c_char_p, c_int, c_void_p, cast
pam, libc = ctypes.CDLL("libpam.so.0"), ctypes.CDLL(None)
libc.calloc.restype = libc.strdup.restype = c_void_p
class Message(Structure):
    _fields_ = [("style", c_int), ("text", c_char_p)]
class Answer(Structure):
    _fields_ = [("text", c_void_p), ("code", c_int)]
Talk = CFUNCTYPE(c_int, c_int, POINTER(POINTER(Message)), POINTER(POINTER(Answer)), c_void_p)
class Conversation(Structure):
    _fields_ = [("talk", Talk), ("data", c_void_p)]
service, user, password, *steps = sys.argv[1:]
def talk(count, messages, answers, _):
    given = cast(libc.calloc(count, ctypes.sizeof(Answer)), POINTER(Answer))
    for number in range(count):
        if messages[number].contents.style in (1, 2):
            given[number].text = libc.strdup(password.encode())
    answers[0] = given
    return 0
handle, conversation = c_void_p(), Conversation(Talk(talk), None)
assert pam.pam_start(service.encode(), user.encode(), byref(conversation), byref(handle)) == 0
for step in steps:
    name, flags = step.split(":")
    print(step, getattr(pam, f"pam_{name}")(handle, int(flags, 0)))
pam.pam_end(handle, 0)
"""


def prepare_pam(machine):
    machine.run("cat > /tmp/pam.py", text=PAM.encode())
    machine.run("printf 'auth include system-auth\n-auth optional pam_zestsecrets.so\naccount include system-auth\n' | sudo tee /etc/pam.d/test-lock")
    machine.run("printf 'session optional pam_zestsecrets.so\n' | sudo tee /etc/pam.d/test-session")


def keyring(machine, user="olga"):
    return machine.run(of(user, "zestsecrets status"))


STORE = "sh -c 'printf hidden-word | timeout 10 secret-tool store --label=Mail site mail'"
LOOKUP = "timeout 10 secret-tool lookup site mail"


def secrets(machine):
    install_zestsecrets(machine)
    begin(machine)
    olga(machine, "lemon")
    unlocked = lambda: machine.wait("unlocked secrets", of("olga", "zestsecrets status"), lambda output: "secrets: unlocked" in output and "use: zestsecrets" in output, 10)
    unlocked()
    machine.run(of("olga", STORE))
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    script = "import secretstorage as s; c = s.get_default_collection(s.dbus_init()); print([i.get_secret() for i in c.search_items({\"site\": \"mail\"})])"
    assert machine.run(of("olga", f"python3 -c '{script}'")) == "[b'hidden-word']"
    assert "hidden-word" not in machine.run("sudo cat /home/olga/.local/share/zestsecrets/secrets")
    step(machine, "logging in creates and unlocks zestsecrets, and programs use it")

    leave(machine)
    olga(machine, "lemon")
    unlocked()
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    step(machine, "the next login unlocks it again")

    left = "sudo -u olga setsid -f sleep 300 < /dev/null > /dev/null 2>&1"
    scope = "/sys/fs/cgroup$(cut -d: -f3 /proc/$(pgrep -u olga -x Hyprland | head -1)/cgroup)"
    machine.run(f"{left}; pgrep -u olga -x sleep | sudo tee {scope}/cgroup.procs")
    end_session(machine, "olga")
    assert machine.run("pgrep -u olga -x sleep")
    assert "secrets: locked" in machine.run(of("olga", "zestsecrets status"))
    machine.run("sudo pkill -u olga -x sleep")
    step(machine, "logging out locks it, also when a program of the session is left")

    services_end(machine)
    machine.run("sudo chage -d 0 olga")
    olga(machine, "lemon", "lemon", "quincetree", "quincetree")
    unlocked()
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    leave(machine)
    olga(machine, "quincetree")
    unlocked()
    step(machine, "a password that has expired is changed at the login, also for zestsecrets")

    machine.run("echo '-password  optional  pam_zestsecrets.so' | sudo tee -a /etc/pam.d/passwd")
    machine.run("sudo -u olga passwd", text=b"quincetree\nmelonorchard\nmelonorchard\n")
    machine.run(of("olga", "zestsecrets lock"))
    leave(machine)
    olga(machine, "melonorchard")
    unlocked()
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    step(machine, "passwd changes the password of zestsecrets too")

    prepare_pam(machine)
    unlock_screen = lambda password: machine.run(of("olga", f"python3 /tmp/pam.py test-lock olga {password} authenticate:0 setcred:8"))
    file = "sudo sha256sum /home/olga/.local/share/zestsecrets/secrets"
    machine.run(of("olga", "zestsecrets lock"))
    before = machine.run(file)
    assert "authenticate:0 0" not in unlock_screen("quincetree")
    assert "secrets: locked" in keyring(machine)
    assert "authenticate:0 0" in unlock_screen("melonorchard")
    assert "secrets: unlocked" in keyring(machine) and machine.run(file) == before
    machine.run("sudo faillock --user olga --reset")
    step(machine, "a lock screen that runs as the user unlocks zestsecrets again")

    leave(machine)
    machine.run("echo olga:plumgarden | sudo chpasswd")
    olga(machine, "plumgarden")
    status = machine.wait("the new login password", of("olga", "zestsecrets status"), lambda output: "login password: new" in output, 10)
    assert "secrets: locked" in status, status
    typed(machine, "olga", "zestsecrets unlock", "melonorchard")
    status = keyring(machine)
    assert "secrets: unlocked" in status and "login password: new" not in status, status
    leave(machine)
    olga(machine, "plumgarden")
    unlocked()
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    step(machine, "a login password that root has set is taken over after the old one was entered once")

    key = next(line.strip() for line in typed(machine, "olga", "zestsecrets recovery new", "plumgarden").splitlines() if line.count("-") == 8)
    typed(machine, "olga", "zestsecrets password", "plumgarden", "other", "other")
    machine.run(of("olga", "zestsecrets lock"))
    typed(machine, "olga", "zestsecrets recovery use", key, "plumgarden", "plumgarden")
    assert "secrets: unlocked" in keyring(machine)
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    step(machine, "the recovery key replaces a lost password")

    machine.run(of("olga", "systemctl --user mask zestsecrets.service zestsecrets.socket"))
    leave(machine)
    olga(machine, "plumgarden")
    time.sleep(1)
    assert machine.run("pgrep -u olga -f '^/usr/bin/zestsecrets serve' || true") == "", "zestsecrets runs although it is masked"
    assert "zestsecrets" not in machine.run("ps -u zestlogin -o args="), "the login screen has a keyring"
    step(machine, "a user can turn zestsecrets off")


PINENTRY = """#!/bin/sh
echo "OK ready"
while read -r line; do
    case "$line" in
        GETPIN) echo "D lemon"; echo OK ;;
        *) echo OK ;;
    esac
done
"""


def passwordless(machine):
    install_zestsecrets(machine)
    prepare_pam(machine)
    begin(machine)
    olga(machine, "lemon")
    machine.wait("unlocked secrets", of("olga", "zestsecrets status"), lambda output: "secrets: unlocked" in output, 10)
    machine.run(of("olga", STORE))
    file = "/var/lib/zestsecrets/$(id -u olga)"
    session = lambda step: machine.run(f"sudo python3 /tmp/pam.py test-session olga '' {step}_session:0")

    session("close")
    assert "secrets: locked" in keyring(machine)
    session("open")
    assert "secrets: locked" in keyring(machine), "the secrets are unlocked without a password"
    refused = machine.run("sudo zestsecrets passwordless-key new; sudo PKEXEC_UID=0 zestsecrets passwordless-key new; zestsecrets passwordless-key new; sudo ls /var/lib/zestsecrets", check=False)
    assert refused.count("started by pkexec") == 3 and "No such file" in refused, refused
    typed(machine, "olga", "zestsecrets passwordless on", "lemon", "lemon")
    assert machine.run(f"sudo stat -c '%U %a' /var/lib/zestsecrets {file}").splitlines() == ["root 700", "root 600"]
    assert "passwordless: on" in keyring(machine)
    session("open")
    assert "secrets: unlocked" in keyring(machine)
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    step(machine, "a login without a password unlocks the secrets with the key of root")

    machine.run(f"sudo cp {file} /tmp/key && sudo chmod 644 /tmp/key")
    assert "root" not in machine.run(of("olga", f"cat {file} 2>&1 || true"))
    opened = machine.run(of("olga", "sh -c 'systemd-creds decrypt --no-ask-password --name=zestsecrets-$(id -u) /tmp/key - > /dev/null 2>&1 && echo open || echo refused'"))
    assert opened == "refused", "a program of the user can open the key of root"
    typed(machine, "olga", "zestsecrets password", "lemon", "other", "other")
    session("close")
    session("open")
    assert "secrets: unlocked" in keyring(machine), "a new password makes the key of root useless"
    step(machine, "programs of the user cannot open that key, and it survives a new password")

    typed(machine, "olga", "zestsecrets passwordless off", "lemon")
    assert machine.run(f"sudo ls {file} 2>&1 || true").endswith("No such file or directory")
    session("close")
    session("open")
    status = keyring(machine)
    assert "secrets: locked" in status and "passwordless: off" in status, status
    typed(machine, "olga", "zestsecrets unlock", "other")
    typed(machine, "olga", "zestsecrets password", "other", "lemon", "lemon")
    step(machine, "it can be turned off")

    machine.run("sudo install -m755 /dev/stdin /usr/local/bin/test-pinentry", text=PINENTRY.encode())
    machine.run(of("olga", "systemctl --user set-environment ZESTSECRETS_PINENTRY=/usr/local/bin/test-pinentry"))
    machine.run(of("olga", "systemctl --user restart zestsecrets"))
    agent = of("olga", "python3 /tmp/typed.py \"timeout 15 pkttyagent --process $(pgrep -u olga -f 'systemd --user')\" lemon > /tmp/agent 2>&1")
    call = of("olga", "busctl --user --timeout=60 call org.zest.Secrets /org/zest/Settings1 org.zest.Settings1 Apply s ")
    answer = machine.run(f"{agent} & sleep 1; {call} '{{\"passwordless\": true}}'; code=$?; wait; cat /tmp/agent; exit $code")
    assert "passwordless: on" in keyring(machine), answer
    machine.run(of("olga", "zestsecrets lock"))
    session("open")
    assert "secrets: unlocked" in keyring(machine)
    step(machine, "the settings page turns it on too")


def together(machine):
    install_zestsecrets(machine)
    begin(machine)
    olga(machine, "lemon")
    is_now = lambda state: machine.wait(f"{state} secrets", of("olga", "zestsecrets status"), lambda output: f"secrets: {state}" in output, 15)
    is_now("unlocked")
    machine.run(of("olga", STORE))
    machine.run("sudo -u olga -H sh -c 'mkdir -p ~/.config/zestsecrets && echo lock-with-screen = true > ~/.config/zestsecrets/config.toml'")
    machine.run(of("olga", "systemctl --user reload zestsecrets"))
    desktop_of(machine, "olga")
    in_session(machine, "olga", "zestlogin lock")
    locked(machine, "olga", True)
    is_now("locked")
    time.sleep(1.5)
    machine.type("lemon")
    machine.press("ret")
    locked(machine, "olga", False)
    is_now("unlocked")
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    step(machine, "the secrets are locked with the screen, and its password unlocks them")

    typed(machine, "olga", "zestsecrets passwordless on", "lemon", "lemon")
    configure(machine, '[autologin]\nuser = "olga"\nsession = "hyprland"\n')
    before = machine.run("cat /proc/sys/kernel/random/boot_id")
    machine.run("sudo systemctl reboot", check=False)
    machine.boot(before)
    machine.wait("the session", SEATED, lambda output: "olga user" in output)
    is_now("unlocked")
    assert machine.run(of("olga", LOOKUP)) == "hidden-word"
    step(machine, "an automatic login unlocks the secrets when this was set up")


def imports(machine):
    begin(machine)
    olga(machine, "lemon")
    machine.wait("gnome-keyring-daemon", "pgrep -u olga -f gnome-keyring-daemon")
    machine.run(of("olga", STORE))
    machine.run(of("olga", "sh -c 'printf other-word | timeout 10 secret-tool store --label=Bank site bank user olga'"))
    install_zestsecrets(machine)
    leave(machine)
    olga(machine, "lemon")
    machine.wait("unlocked secrets", of("olga", "zestsecrets status"), lambda output: "secrets: unlocked" in output, 10)
    said = typed(machine, "olga", "zestsecrets import --gnome", "lemon")
    assert "added: 2" in said, said
    assert machine.run(of("olga", "zestsecrets get site=mail")) == "hidden-word"
    assert machine.run(of("olga", "zestsecrets get user=olga")) == "other-word"
    step(machine, "the keyrings of GNOME Keyring are imported")

    machine.run(of("olga", "sh -c 'systemctl --user stop zestsecrets.service; gnome-keyring-daemon --start --components=secrets; systemctl --user start zestsecrets.service'"))
    typed(machine, "olga", "zestsecrets unlock", "lemon")
    status = keyring(machine)
    assert "use: another keyring" in status, status
    said = machine.run(of("olga", "timeout 20 zestsecrets import --running"))
    assert "added: 0" in said and "there already: 2" in said, said
    step(machine, "the same entries are copied from a running GNOME Keyring")


def gnome(machine):
    begin(machine)
    for _ in range(2):
        olga(machine, "lemon")
        machine.wait("gnome-keyring-daemon", "pgrep -u olga -f gnome-keyring-daemon")
        machine.run(of("olga", STORE))
        assert machine.run(of("olga", LOOKUP)) == "hidden-word"
        leave(machine)
    step(machine, "logging in unlocks the GNOME keyring")


def open_wallet(machine):
    time.sleep(1.5)
    process = "/proc/$(pgrep -u olga -x Hyprland | head -1)"
    login = machine.run(f"sudo cat {process}/environ | tr '\\0' '\\n' | grep ^PAM_KWALLET5_LOGIN=")
    display = machine.run("sudo ls /run/user/$(id -u olga) | grep -m1 '^wayland-[0-9]*$'")
    machine.run(of("olga", f"env {login} WAYLAND_DISPLAY={display} QT_QPA_PLATFORM=wayland HOME=/home/olga /usr/lib/pam_kwallet_init"))
    ask = of("olga", "sh -c 'printf hidden-word | timeout 10 kwallet-query -w mail kdewallet && timeout 10 kwallet-query -r mail kdewallet'")
    assert "hidden-word" in machine.run(ask)


def kwallet(machine):
    machine.run("sudo pacman -R --noconfirm gnome-keyring")
    machine.run("printf '[Wallet]\nEnabled=true\nFirst Use=false\n' | sudo -u olga sh -c 'mkdir -p ~/.config; cat > ~/.config/kwalletrc'")
    begin(machine)
    olga(machine, "lemon")
    leave(machine)
    step(machine, "a session that does not set KWallet up ends with the logout")
    for word in ("lemon", "lemon"):
        olga(machine, word)
        open_wallet(machine)
        leave(machine)
    step(machine, "logging in unlocks KWallet")

    olga(machine, "lemon")
    install_zestsecrets(machine)
    open_wallet(machine)
    machine.run(of("olga", "sh -c 'systemctl --user daemon-reload && systemctl --user start zestsecrets.socket zestsecrets.service'"))
    typed(machine, "olga", "zestsecrets unlock", "lemon", "lemon")
    status = keyring(machine)
    assert "secrets: unlocked" in status and "use: another keyring" in status, status
    said = machine.run(of("olga", "timeout 20 zestsecrets import --running"))
    assert "added: 1" in said, said
    assert machine.run(of("olga", "zestsecrets get user=mail")) == "hidden-word"
    step(machine, "the passwords of a running KWallet are copied")


SEARCH = """
import os, re, sys
words = [word[::-1].encode() for word in sys.argv[1:]]
for number in filter(str.isdigit, os.listdir("/proc")):
    if int(number) == os.getpid():
        continue
    try:
        name = open(f"/proc/{number}/cmdline", "rb").read().replace(b"\\0", b" ").decode(errors="replace").strip()
        maps = open(f"/proc/{number}/maps").read().splitlines()
        memory = open(f"/proc/{number}/mem", "rb", 0)
    except OSError:
        continue
    for line in maps:
        area, rights = line.split()[:2]
        start, end = (int(part, 16) for part in area.split("-"))
        if not rights.startswith("rw") or end - start > 1 << 28:
            continue
        try:
            memory.seek(start)
            data = memory.read(end - start)
        except (OSError, ValueError, OverflowError):
            continue
        for index, word in enumerate(words):
            if word in data:
                print(index, number, name[:60], line.split()[-1])
"""


def security(machine):
    password, secret = "quincetreeorchard", "hidden-word-of-olga"
    install_zestsecrets(machine)
    machine.run("sudo chpasswd", text=f"olga:{password}\n".encode())
    machine.run("cat > /tmp/search.py", text=SEARCH.encode())
    begin(machine)
    refused = lambda command: machine.run(f"{command} > /dev/null 2>&1 && echo open || echo refused")
    outsider = "sudo -u nobody"
    connect = "python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).connect(sys.argv[1])'"
    assert machine.run(f"sudo {connect} /run/zestlogin/socket && echo open") == "open"
    assert refused(f"{outsider} {connect} /run/zestlogin/socket") == "refused"
    screen = f"$({GREET})"
    assert refused(f"sudo -u zestlogin cat /proc/{screen}/environ") == "refused"
    step(machine, "other users cannot reach the login service, and the memory of the login screen is closed")

    olga(machine, password)
    machine.wait("unlocked secrets", of("olga", "zestsecrets status"), lambda output: "secrets: unlocked" in output, 10)
    machine.run(of("olga", "timeout 10 secret-tool store --label=Mail site mail"), text=secret.encode())
    machine.run("cat > /tmp/words", text=f"{password}\n{secret}\n".encode())
    service = machine.run("pgrep -u olga -f '^/usr/bin/zestsecrets serve'")
    for file in ("environ", "maps", "mem"):
        assert refused(f"sudo -u olga head -c 1 /proc/{service}/{file}") == "refused", file
    group = machine.run(f"cut -d: -f3 /proc/{service}/cgroup")
    assert machine.run(f"cat /sys/fs/cgroup{group}/memory.swap.max") == "0"
    for path in ("/home/olga/.local/share/zestsecrets/secrets", "/run/user/$(id -u olga)/zestsecrets/socket"):
        assert refused(f"{outsider} stat {path}") == "refused", path
    assert machine.run("sudo stat -c %a /home/olga/.local/share/zestsecrets /home/olga/.local/share/zestsecrets/secrets").split() == ["700", "600"]
    worker = machine.run("pgrep -f '^zestlogin worker login'")
    assert machine.run(f"grep VmLck /proc/{worker}/status").split()[1] != "0"
    step(machine, "other users and other programs cannot read the memory or the files of the keyring")

    found = machine.run(f"sudo python3 /tmp/search.py {password[::-1]} {secret[::-1]}").splitlines()
    print("\n".join(["memory: 0 is the password, 1 is the secret", *found]), flush=True)
    holders = {int(line.split()[1]) for line in found if line.startswith("0 ")}
    assert int(service) not in holders, "the keyring service has the login password"
    assert int(worker) not in holders, "the login service still has the login password"
    assert machine.run("sudo grep -rlaF -f /tmp/words /home/olga /var/lib/zestlogin /run/user /run/zestlogin 2> /dev/null || true") == "", "a file has the password"
    assert machine.run("sudo journalctl -b --no-pager | grep -cF -f /tmp/words || true") == "0", "the journal has the password"
    machine.run(of("olga", "zestsecrets lock"))
    found = machine.run(f"sudo python3 /tmp/search.py {password[::-1]} {secret[::-1]}").splitlines()
    assert not [line for line in found if line.split()[1] == service], f"the locked service has secrets:\n{found}"
    step(machine, "the password is not in the login service, the keyring service, a file or the journal, and locking forgets the secrets")

    leave(machine)
    for _ in range(3):
        machine.type("apple")
        machine.press("ret")
        time.sleep(3.5)
    machine.type(password)
    machine.press("ret")
    time.sleep(3.5)
    machine.picture("1-locked-out")
    assert "olga user" not in machine.run(SEATED), "three wrong passwords do not lock the account"
    machine.run("sudo faillock --user olga --reset")
    machine.type(password)
    machine.press("ret")
    time.sleep(6)
    olga(machine, password)
    step(machine, "three wrong passwords lock the account for a time")


def speaking(machine):
    configure(machine, "speech = true\n")
    loudest = lambda: max((abs(level) for (level,) in struct.iter_unpack("<h", SOUND.read_bytes()[44:][: SOUND.stat().st_size // 2 * 2 - 44])), default=0)
    machine.boot()
    assert loudest() < 100, "there is sound before the login screen"
    begin(machine)
    time.sleep(3)
    programs = machine.run("sudo journalctl -b -t zestlogin --no-pager | grep -i espeak || true")
    assert programs == "", programs
    level = loudest()
    assert level > 1000, f"nothing is said: the loudest sound is {level}"
    step(machine, "the login screen is read aloud")


SOUND = WORK / "speaking.wav"
MORE = {
    "speaking": ["-audiodev", f"wav,id=sound,path={SOUND}", "-device", "intel-hda", "-device", "hda-output,audiodev=sound"],
    "seats": ["-device", "virtio-gpu-pci,id=second,xres=1024,yres=768", "-device", "qemu-xhci", "-device", "usb-kbd,display=second"],
    "resting": ["-device", "virtio-multitouch-pci"],
}


def perform(number, part, base):
    name = part.__name__
    with Machine(overlay(base, f"{name}.qcow2"), name, number, MORE.get(name, ())) as machine:
        try:
            machine.boot()
            install(machine)
            part(machine)
        except Exception as error:
            machine.picture("failed")
            log = machine.run(MESSAGES, check=False)
            step(machine, f"FAILED: {type(error).__name__}: {error}\n{log}")
            return name
    step(machine, "passed")
    return None


base = prepare()
parts = [part for part in (login, others, layouts, lock, restart, monitors, backgrounds, settings, bus, console, endings, switching, hiding, automatic, fingers, x11, seats, resting, speaking, together, secrets, passwordless, imports, gnome, kwallet, security) if part.__name__ in sys.argv[1:] or not sys.argv[1:]]
free = int(next(line for line in Path("/proc/meminfo").read_text().splitlines() if line.startswith("MemAvailable")).split()[1])
with ThreadPoolExecutor(max(1, min(12, free // MEMORY_OF_ONE))) as pool:
    failures = [failure for failure in pool.map(perform, range(len(parts)), parts, [base] * len(parts)) if failure]
if failures:
    sys.exit("Failed: " + ", ".join(failures))
print("All parts passed")
