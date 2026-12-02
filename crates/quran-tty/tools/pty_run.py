#!/usr/bin/env python3
"""Run the real quran-tty binary in a pseudo-terminal with scripted keys.

    python3 -I crates/quran-tty/tools/pty_run.py target/debug/quran-tty COLSxROWS TERM 'keys' [args...]

Keys are sent one at a time; `<enter>`, `<esc>`, `<tab>`, `<bs>`, `<c-o>`,
`<wait>` and `<resize>` are understood. The screen quran-tty draws is reconstructed
with pyte and printed at each `<snap>` (`<status>` prints its last two rows); at the end the script reports the exit
status and whether the terminal was put back (alternate screen left,
cursor shown, raw mode off).
"""
import fcntl
import os
import pty
import re
import select
import struct
import sys
import termios
import time

import pyte

SPECIAL = {
    "<enter>": b"\r",
    "<esc>": b"\x1b",
    "<tab>": b"\t",
    "<bs>": b"\x7f",
    "<c-o>": b"\x0f",
    "<c-c>": b"\x03",
    "<left>": b"\x1b[D",
    "<right>": b"\x1b[C",
}


def main():
    binary, size, term, keys = sys.argv[1:5]
    args = sys.argv[5:]
    cols, rows = map(int, size.split("x"))
    pid, fd = pty.fork()
    if pid == 0:
        env = dict(os.environ, TERM=term, COLORTERM="truecolor")
        for k in ("KITTY_WINDOW_ID", "TMUX"):
            env.pop(k, None)
        os.execvpe(binary, [binary] + args, env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * 10, rows * 20))
    screen = pyte.Screen(cols, rows)
    stream = pyte.ByteStream(screen)
    raw = bytearray()

    def pump(seconds):
        end = time.time() + seconds
        while True:
            left = end - time.time()
            if left <= 0:
                return True
            r, _, _ = select.select([fd], [], [], left)
            if fd in r:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return False
                if not data:
                    return False
                raw.extend(data)
                stream.feed(data)

    def snap(label):
        print(f"--- screen after {label}")
        for line in screen.display:
            print(line.rstrip())

    alive = pump(1.0)
    tokens = re.findall(r"<[a-z-]+>|.", keys, flags=re.S)
    sent = ""
    for tok in tokens:
        if not alive:
            break
        if tok == "<snap>":
            snap(repr(sent))
            continue
        if tok == "<status>":
            # Just the hint row and the status bar.
            lines = [l.rstrip() for l in screen.display]
            print(f"--- after {sent!r}\n    {lines[-2]}\n    {lines[-1]}")
            sent = ""
            continue
        if tok == "<wait>":
            alive = pump(0.5)
            continue
        if tok == "<resize>":
            fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows - 5, cols - 20, (cols - 20) * 10, (rows - 5) * 20))
            screen.resize(rows - 5, cols - 20)
            os.kill(pid, 28)  # SIGWINCH
            alive = pump(0.5)
            sent += tok
            continue
        os.write(fd, SPECIAL.get(tok, tok.encode()))
        sent += tok
        alive = pump(0.15)
    # Whatever is left until the program exits.
    deadline = time.time() + 5
    status = None
    while time.time() < deadline:
        pump(0.1)
        done, st = os.waitpid(pid, os.WNOHANG)
        if done:
            status = st
            break
    if status is None:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
        print("RESULT: did not exit, killed")
        sys.exit(1)
    pump(0.2)
    text = bytes(raw)
    entered = text.count(b"\x1b[?1049h")
    left = text.count(b"\x1b[?1049l")
    last_show = text.rfind(b"\x1b[?25h")
    last_hide = text.rfind(b"\x1b[?25l")
    osc52 = re.findall(rb"\x1b\]52;c;([A-Za-z0-9+/=]*)\x07", text)
    titles = re.findall(rb"\x1b\]0;([^\x07]*)\x07", text)
    kitty = text.count(b"\x1b_G")
    print(f"RESULT: exit status {os.waitstatus_to_exitcode(status)}")
    print(f"  bytes written: {len(text)}")
    print(f"  alternate screen entered {entered}x, left {left}x")
    print(f"  cursor shown at the end: {last_show > last_hide}")
    print(f"  title pushed/popped: {text.count(bytes([27]) + b'[22;0t')}/{text.count(bytes([27]) + b'[23;0t')}")
    print(f"  titles set: {[t.decode('utf-8', 'replace') for t in titles][-6:]}")
    print(f"  OSC 52 copies: {[c.decode() for c in osc52]}")
    print(f"  kitty graphics escapes: {kitty}")
    # After exit, pyte's screen is the main screen again; show what is left.
    leftovers = [l.rstrip() for l in screen.display if l.strip()]
    print(f"  main screen after exit: {leftovers[:3]}")


if __name__ == "__main__":
    main()
