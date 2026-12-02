#!/usr/bin/env python3
"""Simulated screenshot of tq running in a kitty-graphics terminal.

    python3 scripts/kitty_shot.py BINARY COLSxROWS 'keys' OUT.png [args...]

Runs the real binary in a pseudo-terminal that claims to be kitty, sends the
scripted keys, and reconstructs what a terminal would show: the text cells
(via pyte) with every kitty graphics image decoded from the escape codes and
pasted where it was placed. `<shot>` in the key script writes the picture
(numbered when used more than once); `<enter>`, `<esc>`, `<tab>` and `<wait>`
are understood. The program should be told to quit at the end.

This is a decoder written from the protocol spec, not a real terminal: it
proves that what tq emits decodes to the intended pixels in the intended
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

    def __init__(self, cols, rows):
        self.cols, self.rows = cols, rows
        self.screen = pyte.Screen(cols, rows)
        self.stream = pyte.ByteStream(self.screen)
        self.images = {}  # id -> (col, row, cols, rows, PIL image)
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
        if action == "d":
            what = first.get("d", "a")
            if what in "iI":
                self.images.pop(int(first["i"]), None)
            elif what in "aA":
                self.images.clear()
            self.log.append(f"delete {first}")
        elif action == "T":
            if first.get("o") == "z":
                data = zlib.decompress(data)
            assert first.get("f", "32") == "32", first
            w, h = int(first["s"]), int(first["v"])
            assert len(data) == w * h * 4, f"{w}x{h} needs {w*h*4} bytes, got {len(data)}"
            img = Image.frombytes("RGBA", (w, h), data)
            col, row = self.screen.cursor.x, self.screen.cursor.y
            self.images[int(first["i"])] = (col, row, int(first.get("c", 0)), int(first.get("r", 0)), img)
            self.log.append(f"image id={first['i']} {w}x{h}px at col {col} row {row}, {first.get('c')}x{first.get('r')} cells")
        else:
            self.log.append(f"other {first}")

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
        for col, row, c, r, pic in self.images.values():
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
    config = tempfile.mkdtemp(prefix="tq-shot-")
    pid, fd = pty.fork()
    if pid == 0:
        env = dict(os.environ, TERM="xterm-kitty", COLORTERM="truecolor", TQ_CONFIG_DIR=config)
        env.pop("TMUX", None)
        os.execvpe(binary, [binary] + args, env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * CW, rows * CH))
    term = Terminal(cols, rows)
    total = 0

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
            print(f"wrote {name}")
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
