"""Discovery of the functions of the code modules the game loads at 0x01B00000 (battle effects, title card).

The functions below are copied from the ffxdecomp project, tools/audit_overlays.py (`decode`) and
tools/overlay_map.py (all the others), and are under its licence:

    MIT License

    Copyright (c) 2026 Chris Hasiński and contributors

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.
"""
import bisect
import struct

BASE = 0x01B00000
NOP = 0


def decode(b,limit=None):
 kind=b[0];expected=struct.unpack_from('<I',b,1)[0]
 if kind==0:return b[5:5+(min(expected,limit) if limit else expected)]
 if kind not in (1,2):raise ValueError(kind)
 out=bytearray();p=5
 while True:
  c=b[p];p+=1
  if c==0:break
  if c<126:out.extend(b[p:p+c]);p+=c
  elif c==126:n=b[p]+4;v=b[p+1];p+=2;out.extend(bytes([v])*n)
  elif c==127:n=struct.unpack_from('<H',b,p)[0];v=b[p+2];p+=3;out.extend(bytes([v])*n)
  else:
   n=(((c>>3)&15) if kind==1 else ((c>>4)&7))+3
   dist=((c&(7 if kind==1 else 15))<<8)+b[p]+1;p+=1
   for _ in range(n):out.append(out[-dist] if len(out)>=dist else 0)
  if limit and len(out)>=limit:return bytes(out[:limit])
 assert len(out)==expected,(len(out),expected)
 return bytes(out)


def plausible(x):
    """Rough 'could be an instruction gcc emitted' test (mirrors tools/audit_overlays.py)."""
    op = x >> 26; rs = (x >> 21) & 31; rt = (x >> 16) & 31; fn = x & 63
    if x == 0xFFFFFFFF or op in (0x13, 0x1D, 0x3B):
        return False
    if op == 15 and (rs != 0 or rt == 0):
        return False
    if op == 0 and fn not in {0, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 17, 18, 19, 20, 22, 23, 24, 25, 26, 27,
                              28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 42, 43, 44, 45, 46, 47, 56, 58, 59, 60, 62, 63}:
        return False
    return True


def trace(w, end, seeds):
    def inside(p):
        return 0x40 <= p < end and p % 4 == 0
    seen = set(); calls = set(); todo = [s for s in seeds if inside(s)]
    while todo:
        p = todo.pop()
        while inside(p) and p not in seen:
            x = w[p // 4]
            if not plausible(x) or (x == 0 and not any(w[p // 4:p // 4 + 8])):
                break
            seen.add(p)
            op = x >> 26; fn = x & 63; rs = (x >> 21) & 31; rt = (x >> 16) & 31
            direct = op in (2, 3); jr = op == 0 and fn in (8, 9)
            branch = op in (4, 5, 6, 7, 20, 21, 22, 23) or (op == 1 and rt in (0, 1, 2, 3, 16, 17, 18, 19)) or (op in (16, 17, 18) and rs == 8)
            if direct or jr or branch:
                if inside(p + 4):
                    seen.add(p + 4)
                if direct:
                    dest = ((x & 0x3FFFFFF) << 2) - BASE
                    if inside(dest):
                        todo.append(dest)
                        # A jump over a single conditional branch can rejoin the
                        # same basic block as that branch's fallthrough (9194:AC80).
                        # Trace the join, but only independent calls seed an entry.
                        join = False
                        if op == 2 and dest == p + 16:
                            branch = w[(p + 8) // 4]
                            if branch >> 26 in (4, 5) and (branch >> 21 & 31) != (branch >> 16 & 31):
                                join = branch_dest(branch, p + 8) > dest
                        if not join:
                            calls.add(dest)
                    if op == 2:
                        break
                elif jr:
                    if fn == 8:
                        break
                else:
                    imm = x & 0xFFFF; imm -= 0x10000 if imm & 0x8000 else 0
                    dest = p + 4 + imm * 4
                    if inside(dest):
                        todo.append(dest)
                    if op == 4 and rs == rt:
                        break
                p += 8
            else:
                p += 4
    return seen, calls


def lohi_pointers(w, lo, hi):
    """Addresses built by lui r,hi / addiu r',r,lo pairs inside [lo, hi)."""
    out = set(); last = {}
    for p in range(lo, hi, 4):
        x = w[p // 4]; op = x >> 26; rs = (x >> 21) & 31; rt = (x >> 16) & 31
        if op == 15:
            last[rt] = (x & 0xFFFF) << 16
        elif op == 9 and rs in last:
            imm = x & 0xFFFF; imm -= 0x10000 if imm & 0x8000 else 0
            out.add(last[rs] + imm - BASE)
    return out


def discover(w, end):
    hdr = [x - BASE for i, x in enumerate(w[:16]) if i != 7]
    pro = set()
    for p in range(0x40, end - 32, 4):
        x = w[p // 4]
        if x >> 16 == 0x27BD and (x & 0xFFFF) >= 0xF000 and (x & 0xFFFF) % 8 == 0 and \
                any(z >> 16 in (0xFFBF, 0xAFBF, 0x7FBF) for z in w[p // 4 + 1:p // 4 + 12]):
            pro.add(p)
    # gcc may schedule e.g. a lui before the sp adjust: a prologue seeds tracing, but is only
    # trusted as a function start when it follows padding or the delay slot of a jr ra / j.
    trusted = {p for p in pro if w[p // 4 - 1] == NOP or w[p // 4 - 2] == 0x03E00008 or w[p // 4 - 2] >> 26 == 2}
    words = {x - BASE for x in w[:end // 4] if BASE <= x < BASE + end and x % 4 == 0}
    seeds = set(hdr) | pro
    seen, calls = trace(w, end, seeds)
    datawords = set(); codeptrs = set()
    for _ in range(4):
        if not seen:
            break
        lo, hi = min(seen), max(seen) + 4
        ok = lambda p: lo <= p < hi and p not in seen and p % 4 == 0 and w[p // 4] and plausible(w[p // 4])
        dw = {p for p in words if ok(p)}
        cp = {p for p in lohi_pointers(w, lo, hi) if ok(p)}
        if not dw and not cp:
            break
        datawords |= dw; codeptrs |= cp
        seeds |= dw | cp
        seen, calls = trace(w, end, seeds)

    def start_like(p):
        # data words also hold switch tables (case labels): only a word that points right after
        # a function end (jr ra / j + delay slot, optionally one alignment nop) or at a trusted
        # prologue is taken as a function start; the others only seed tracing.
        if p in trusted:
            return True
        for k in (2, 3):
            if k == 3 and w[p // 4 - 1] != NOP:
                continue
            y = w[p // 4 - k]
            if y == 0x03E00008 or (y >> 26 == 2 and not (BASE <= (y & 0x3FFFFFF) << 2 < BASE + end)):
                return True
        return False
    entries = ({s for s in set(hdr) | codeptrs | trusted if s in seen} | {s for s in datawords if s in seen and start_like(s)}
               | {c for c in calls if c in seen})
    return seen, entries, pro


def branch_dest(x, p):
    op = x >> 26; rt = (x >> 16) & 31; rs = (x >> 21) & 31
    if op in (4, 5, 6, 7, 20, 21, 22, 23) or (op == 1 and rt in (0, 1, 2, 3, 16, 17, 18, 19)) or (op in (16, 17, 18) and rs == 8):
        imm = x & 0xFFFF; imm -= 0x10000 if imm & 0x8000 else 0
        return p + 4 + imm * 4
    return None


def split(w, lo, hi, entries):
    ent = sorted(e for e in entries if lo <= e < hi)
    funcs = []; p = lo
    while p < hi:
        while p < hi and w[p // 4] == NOP and p not in entries:
            p += 4
        if p >= hi:
            break
        start = p; reach = p
        k = bisect.bisect_right(ent, start)
        nxt = ent[k] if k < len(ent) else hi
        q = p; stop = None
        while q < min(nxt, hi):
            x = w[q // 4]; op = x >> 26; fn = x & 63; rs = (x >> 21) & 31
            d = branch_dest(x, q)
            if d is not None:
                if start <= d < nxt:
                    reach = max(reach, d)
                q += 8; continue
            if op == 2:
                t = ((x & 0x3FFFFFF) << 2) - BASE
                tail = t in entries and t != start or not (lo <= t < hi)
                if not tail and start <= t < nxt:
                    reach = max(reach, t)
                if tail and q + 8 > reach:
                    stop = q + 8; break
                q += 8; continue
            if op == 3 or (op == 0 and fn == 9):
                q += 8; continue
            if op == 0 and fn == 8:
                if rs == 31 and q + 8 > reach:
                    stop = q + 8; break
                q += 8; continue
            q += 4
        if stop is None:
            stop = min(q, nxt, hi)
            while stop - 4 > start and w[stop // 4 - 1] == NOP:
                stop -= 4
        stop = min(stop, hi)
        funcs.append((start, stop))
        p = stop
    return funcs
