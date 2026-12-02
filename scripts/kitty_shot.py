#!/usr/bin/env python3
"""Simulated screenshot of quran-tty running in a kitty-graphics terminal.

    python3 scripts/kitty_shot.py BINARY COLSxROWS 'keys' OUT.png [args...]

Runs the real binary in a pseudo-terminal that claims to be kitty, sends the
scripted keys, and reconstructs what a terminal would show: the text cells
(via pyte) with every kitty graphics image decoded from the escape codes and
pasted where it was placed. `<shot>` in the key script writes the picture
(numbered when used more than once); `<enter>`, `<esc>`, `<tab>` and `<wait>`
are understood. The program should be told to quit at the end.

The pretend terminal also answers quran-tty's startup questions (graphics support,
cell size, device attributes) the way a real one would. Set SHOT_TERMINAL to
choose how it behaves:

    kitty   (default) answers the graphics query; TERM=xterm-kitty
    plain   answers device attributes and sizes only; TERM=xterm-256color
    wsl     like kitty, but with a TERM that gives nothing away, as inside WSL
    silent  answers nothing at all; TERM=xterm-256color

This is a decoder written from the protocol spec, not a real terminal: it
proves that what quran-tty emits decodes to the intended pixels in the intended
cells. Needs `pyte` and `Pillow`.
"""
import base64
import fcntl
import os
import pty
import re
import select
import struct
import sys
import tempfile
import termios
import time
import zlib

import pyte
from PIL import Image, ImageDraw, ImageFont

CW, CH = 10, 20
FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
BOLD = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"
BG, FG = (13, 17, 23), (201, 209, 217)
SPECIAL = {"<enter>": b"\r", "<esc>": b"\x1b", "<tab>": b"\t"}
APC = re.compile(rb"\x1b_G(.*?)\x1b\\", re.S)


class Terminal:
    """Text screen plus the kitty images placed on it."""

    def __init__(self, cols, rows, mode="kitty", reply=lambda data: None):
        self.cols, self.rows = cols, rows
        self.mode, self.reply = mode, reply
        self.screen = pyte.Screen(cols, rows)
        self.stream = pyte.ByteStream(self.screen)
        self.store = {}  # id -> PIL image (uploaded, maybe not shown)
        self.images = {}  # id -> (col, row, cols, rows, z, PIL image): placements
        self.pending = None  # (keys, [payload chunks]) while a chunked upload runs
        self.log = []

    def feed(self, data):
        pos = 0
        for m in APC.finditer(data):
            self.text(data[pos:m.start()])
            self.graphics(m.group(1))
            pos = m.end()
        self.text(data[pos:])

    def text(self, data):
        if b"\x1b[2J" in data:
            # "The clear screen escape code should also clear all images."
            self.images.clear()
        if self.mode != "silent":
            # Answer in the order asked, as a terminal does.
            for q in re.findall(rb"\x1b\[(?:16t|14t|c)", data):
                if q == b"\x1b[16t":
                    self.reply(b"\x1b[6;%d;%dt" % (CH, CW))
                elif q == b"\x1b[14t":
                    self.reply(b"\x1b[4;%d;%dt" % (self.rows * CH, self.cols * CW))
                else:
                    self.reply(b"\x1b[?62;c")
                self.log.append(f"answered {q[1:].decode()}")
        self.stream.feed(data)

    def graphics(self, body):
        control, _, payload = body.partition(b";")
        keys = dict(p.split("=", 1) for p in control.decode().split(",") if p)
        if self.pending is not None:
            assert set(keys) <= {"m", "q"}, f"continuation chunk with keys {keys}"
            self.pending[1].append(payload)
            keys = dict(self.pending[0], m=keys.get("m", "0"))
        else:
            self.pending = (keys, [payload])
        if keys.get("m") == "1":
            return
        first, chunks = self.pending
        self.pending = None
        data = base64.b64decode(b"".join(chunks)) if any(chunks) else b""
        action = first.get("a", "t")
        if action == "q":
            if self.mode in ("kitty", "wsl"):
                extra = ",e=T,U=1" if "e" in first else ""
                self.reply(f"\x1b_Gi={first['i']}{extra};OK\x1b\\".encode())
                self.log.append(f"answered graphics query i={first['i']}")
        elif action == "d":
            what = first.get("d", "a")
            if what in "iI":
                self.images.pop(int(first["i"]), None)
                if what == "I":
                    self.store.pop(int(first["i"]), None)
            elif what in "aA":
                self.images.clear()
            self.log.append(f"delete {what} i={first.get('i')}")
        elif action in ("t", "T"):
            if first.get("o") == "z":
                data = zlib.decompress(data)
            assert first.get("f", "32") == "32", first
            w, h = int(first["s"]), int(first["v"])
            assert len(data) == w * h * 4, f"{w}x{h} needs {w*h*4} bytes, got {len(data)}"
            ident = int(first["i"])
            # New data for an id replaces the image and removes its placements.
            self.images.pop(ident, None)
            self.store[ident] = Image.frombytes("RGBA", (w, h), data)
            self.log.append(f"upload id={ident} {w}x{h}px, {sum(map(len, chunks))} bytes on the wire")
            if action == "T":
                self.place(first)
        elif action == "p":
            self.place(first)
        else:
            self.log.append(f"other {first}")

    def place(self, keys):
        ident = int(keys["i"])
        if ident not in self.store:
            self.log.append(f"place of unknown id={ident} IGNORED")
            return
        col, row = self.screen.cursor.x, self.screen.cursor.y
        c, r, z = int(keys.get("c", 0)), int(keys.get("r", 0)), int(keys.get("z", 0))
        self.images[ident] = (col, row, c, r, z, self.store[ident])
        self.log.append(f"place id={ident} at col {col} row {row}, {c}x{r} cells, z={z}")

    def picture(self):
        img = Image.new("RGB", (self.cols * CW, self.rows * CH), BG)
        d = ImageDraw.Draw(img)
        fonts = {False: ImageFont.truetype(FONT, 15), True: ImageFont.truetype(BOLD, 15)}

        def colour(c, default):
            if c == "default":
                return default
            if re.fullmatch(r"[0-9a-fA-F]{6}", c):
                return tuple(int(c[i:i + 2], 16) for i in (0, 2, 4))
            return default

        for y in range(self.rows):
            for x in range(self.cols):
                ch = self.screen.buffer[y][x]
                fg, bg = colour(ch.fg, FG), colour(ch.bg, BG)
                if ch.reverse:
                    fg, bg = bg, fg
                if bg != BG:
                    d.rectangle([x * CW, y * CH, (x + 1) * CW - 1, (y + 1) * CH - 1], fill=bg)
                if ch.data.strip():
                    d.text((x * CW, y * CH + 1), ch.data, font=fonts[bool(ch.bold)], fill=fg)
        # Lower z first; equal z by image id ("the image with the lower id is
        # considered to have the lower z-index").
        for _, (col, row, c, r, _z, pic) in sorted(self.images.items(), key=lambda kv: (kv[1][4], kv[0])):
            box = (c * CW, r * CH) if c and r else pic.size
            # Both c and r given: fit inside the box keeping the aspect ratio.
            scale = min(box[0] / pic.width, box[1] / pic.height)
            size = (max(1, round(pic.width * scale)), max(1, round(pic.height * scale)))
            shown = pic if size == pic.size else pic.resize(size, Image.LANCZOS)
            img.paste(shown, (col * CW + (box[0] - size[0]) // 2, row * CH + (box[1] - size[1]) // 2), shown)
        return img


def main():
    binary, size, keys, out = sys.argv[1:5]
    args = sys.argv[5:]
    cols, rows = map(int, size.split("x"))
    config = tempfile.mkdtemp(prefix="quran-tty-shot-")
    pid, fd = pty.fork()
    mode = os.environ.get("SHOT_TERMINAL", "kitty")
    if pid == 0:
        term_name = "xterm-kitty" if mode == "kitty" else "xterm-256color"
        env = dict(os.environ, TERM=term_name, COLORTERM="truecolor", QURAN_TTY_CONFIG_DIR=config)
        for name in ("TMUX", "KITTY_WINDOW_ID", "TERM_PROGRAM", "WEZTERM_EXECUTABLE", "WEZTERM_PANE"):
            env.pop(name, None)
        os.execvpe(binary, [binary] + args, env)
    # Inside WSL the pixel size is often not reported; leave it at zero there
    # so the cell size has to come from the terminal's own answer.
    px = (0, 0) if mode == "wsl" else (cols * CW, rows * CH)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, *px))
    term = Terminal(cols, rows, mode, lambda data: os.write(fd, data))
    total = 0
    marks = [0]

    def pump(seconds):
        nonlocal total
        end = time.time() + seconds
        while True:
            left = end - time.time()
            if left <= 0:
                return True
            r, _, _ = select.select([fd], [], [], left)
            if fd in r:
                try:
                    data = os.read(fd, 1 << 20)
                except OSError:
                    return False
                if not data:
                    return False
                total += len(data)
                # Hold back an unfinished escape code until the rest arrives.
                buf = pump.tail + data
                cut = buf.rfind(b"\x1b_G")
                if cut != -1 and buf.find(b"\x1b\\", cut) == -1:
                    pump.tail, buf = buf[cut:], buf[:cut]
                else:
                    pump.tail = b""
                term.feed(buf)

    pump.tail = b""
    alive = pump(1.5)
    shots = 0
    for tok in re.findall(r"<[a-z-]+>|.", keys, flags=re.S):
        if not alive:
            break
        if tok == "<shot>":
            pump(0.6)
            shots += 1
            name = out if shots == 1 else out.replace(".png", f"-{shots}.png")
            term.picture().save(name)
            print(f"wrote {name}  ({total - marks[-1]} bytes from quran-tty since the last shot)")
            marks.append(total)
            for line in term.log:
                print("  ", line)
            term.log.clear()
            continue
        if tok == "<wait>":
            alive = pump(0.5)
            continue
        os.write(fd, SPECIAL.get(tok, tok.encode()))
        alive = pump(0.25)
    deadline = time.time() + 5
    while time.time() < deadline:
        pump(0.1)
        done, status = os.waitpid(pid, os.WNOHANG)
        if done:
            print(f"exit status {os.waitstatus_to_exitcode(status)}, {total} bytes written, images left on screen: {len(term.images)}")
            return
    os.kill(pid, 9)
    print("did not exit, killed")
    sys.exit(1)


if __name__ == "__main__":
    main()
