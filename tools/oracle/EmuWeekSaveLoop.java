// SPDX-License-Identifier: GPL-3.0-or-later
// Run 35 M3: EmuMarker.java (same spec language, same default set-up) plus one command, for the field-by-field
// weekly compare (crates/sim/tests/run35_week_fields.rs, tools/weeksavecase.py):
//   gamesave <out .bin>   (the rest of the line: the path may hold spaces) run the original Game_save 0x65D320 (this = game) on the current emulated state with the
//                         chunk container calls captured (as EmuScenSave.java: select 0x5F1020, create 0x5F1050,
//                         write 0x5F1220; stop at the file save 0x5F1000) and write the unpacked container (chunks
//                         in the saved-game file order 25 .. 19, 16 .. 0, 18) to <out>. Game_save runs
//                         Week_fix_references first, as the port's World::game_save.
// Run 28 A (tools/arrestcase.py): "who <label> <expr>" after the call prints that person (the "p" line, path "w") and,
// for a detective / FBI leader (0x12 / 0x14), the members of his squad +0x98 (path "w.98.<i>"); officers' lines add
// "b8=" (car / prisoner +0xB8); option "trig" writes the trig tables of the stubbed Trig_tables_init (as EmuSteps.java).
// EmuSquad.java plus (run 25 piece B, tools/markercase.py): the person lines also print the queue +0x88 ("qt=" type/flags/id
// of each order) and for 0x1C / 0x1F the count of +0x140 ("q140="); "mk <label> <expr>" after the call prints a
// street-order marker 0x521F90 (done +0x1C, count +0x34, leader +0x68, +0x8C, car +0x90, people, queues +0x6C / +0x7C).
// EmuSteps.java plus "tree <label> <gang expr>" (run 24 piece S, tools/streetsquadcase.py): after the call, every
// person of the gang's lieutenants (+0xFC), their squads +0x114, hoods +0x1A0, gangsters +0x1C0 (and their +0x114)
// one line each, and the markers (+0x68) they point to.
// Loads a real saved game once in the p-code emulator (Game_ctor 0x650EE0 + loader 0x657D90, as EmuWeek.java) and
// then runs several cases of per-tick functions (order steps) on it. Before each case the memory (heap and the
// exe's writable blocks) is put back to the state right after the load, so every case starts from the loaded game.
//   tools\ghidra.ps1 -Proj 3 EmuSteps.java <game dir> <unpacked save .bin> <spec file> [Y<doors.bin>] [stubs/jumps ...]
// Data\Constants.txt is loaded (Constants_load 0x72AED0) unless the option "noconst" is given.
// Address expressions: "g" = game, "@<id hex>" = the object with that game id (lookup 0x664E30 on the game),
// "#<hex>" = an absolute address; then any number of "+<hex>" (add) and "*" (read the dword there).
// e.g. "@1a2+54*+0c" = the flag word of the current order of object 0x1A2.
// Spec file, one command per line ('#' comments):
//   case <name>                 start a case (memory back to the loaded state)
//   func <hex>                  function to call (thiscall, no stack arguments unless "arg")
//   this <expr>                 ECX
//   arg <expr|hex>              next stack argument
//   seed <hex>                  game seed (global 0x9008E4) before the call
//   w <expr> <value hex|expr> <size>  write before the call
//   let <name> <expr>           a variable ("$name" in expressions); "tile <name> <x> <y>": the tile object at (x, y)
//   pre <func hex> <this expr> [arg expr ...]   a set-up call before the step (draws not counted)
//   fill <expr> <hex bytes>     write bytes
//   readpre <expr> <n>          print n bytes now, before the call ("pre <expr> = ...")
//   read <expr> <n>             after the call: print n bytes ("read <expr> = b b b ..."); "$eax" = the return value
//   limit <seconds>             wall-clock limit for each following case's call (prints "case <name> TIMEOUT")
//   goals <label> <expr> <max>  after the call: the goal list object at <expr> (e.g. "$me+54*+54": count i16 at +4,
//                               head +8, next +0x20): prints "goals <label> = <count>" and "goal <label> <i> = <0x28 bytes>"
//   end                         run the case: prints "case <name> ok=<bool> draws=<n> seed=<hex>" and the reads
// Every game random draw (0x712500) is counted; "hit" lines name the caller chain of each draw ("v" option).
// @category OpenGOC
import java.math.BigInteger;
import java.nio.*;
import java.nio.file.*;
import java.util.*;

import ghidra.app.script.GhidraScript;
import ghidra.program.model.listing.Function;
import ghidra.program.model.mem.MemoryBlock;

public class EmuWeekSaveLoop extends GhidraScript {
	// A copy of tools/ghidra_scripts/EmuWeekSave.java (the author's file is not edited) extended for live replay. "gamesave"
	// stubs the file save 0x5F1000 and lets Game_save 0x65D320 return, so the same case can run ticks after a
	// checkpoint -- the full player loop of several weeks in one emulator session (tools/week_chain.py, docs).
	// tools/parity_replay.py adds replay, street and stopending to the original spec language.
	static final long GAME_RAND = 0x712500, CRT_RAND = 0x76b160, SEED = 0x9008e4, FIND_ID = 0x664e30;
	Emu e;
	long game;
	Map<String, Long> vars = new HashMap<>();
	/** The CRT rand() state (0x12345678 at the start of every case, as CRT_START in order_steps_golden.rs). */
	long hold;
	/** Per-case wall-clock limit in seconds ("limit" command, 0 = none). */
	double limitSec;

	String chain(int max) {
		long esp = e.reg("ESP");
		StringBuilder sb = new StringBuilder();
		int n = 0;
		for (int i = 0; i < 96 && n < max; i++) {
			long v = e.u32(esp + 4 * i);
			if (v >= 0x401000 && v < 0x77e000) {
				Function f = getFunctionContaining(toAddr(v));
				if (f != null && getInstructionBefore(toAddr(v)) != null
					&& getInstructionBefore(toAddr(v)).getMnemonicString().startsWith("CALL")) {
					sb.append(" ").append(Long.toHexString(v));
					n++;
				}
			}
		}
		return sb.toString();
	}

	long findId(long id) throws Exception {
		e.call(FIND_ID, game, id);
		if (!e.run(null)) {
			println("id lookup failed for " + Long.toHexString(id));
			return 0;
		}
		return e.reg("EAX");
	}

	long expr(String s) throws Exception {
		int i = 0;
		long v;
		if (s.startsWith("g")) {
			v = game;
			i = 1;
		} else if (s.startsWith("$")) {
			int j = 1;
			while (j < s.length() && (Character.isLetterOrDigit(s.charAt(j)) || s.charAt(j) == '_')) {
				j++;
			}
			v = vars.get(s.substring(1, j));
			i = j;
		} else if (s.startsWith("@") || s.startsWith("#")) {
			int j = 1;
			while (j < s.length() && Character.digit(s.charAt(j), 16) >= 0) {
				j++;
			}
			long n = Long.parseLong(s.substring(1, j), 16);
			v = s.charAt(0) == '@' ? findId(n) : n;
			i = j;
		} else {
			return Long.parseUnsignedLong(s, 16);
		}
		while (i < s.length()) {
			char c = s.charAt(i);
			if (c == '*') {
				v = e.u32(v);
				i++;
			} else if (c == '+' || c == '-') {
				int j = i + 1;
				while (j < s.length() && Character.digit(s.charAt(j), 16) >= 0) {
					j++;
				}
				long n = Long.parseLong(s.substring(i + 1, j), 16);
				v = c == '+' ? v + n : v - n;
				i = j;
			} else {
				throw new IllegalArgumentException("bad expression " + s);
			}
		}
		return v & 0xFFFFFFFFL;
	}

	// --- snapshot of the loaded state ---
	List<long[]> regions = new ArrayList<>();
	List<byte[]> saved = new ArrayList<>();
	long savedHeap;
	int savedAllocs;

	void snapshot() {
		regions.clear();
		saved.clear();
		for (MemoryBlock b : getCurrentProgram().getMemory().getBlocks()) {
			if (b.isWrite() && b.getStart().getOffset() >= 0x400000 && b.getStart().getOffset() < 0x10000000L) {
				regions.add(new long[] { b.getStart().getOffset(), b.getSize() });
			}
		}
		regions.add(new long[] { 0x10000000L, e.heap - 0x10000000L });
		regions.add(new long[] { Emu.TEB, 0x1000 });
		if (e.arenaTop != 0) { // run 32 B: static constructors / sprite tables (the route grids are written)
			regions.add(new long[] { Emu.ARENA, e.arenaTop - Emu.ARENA });
		}
		for (long[] r : regions) {
			byte[] all = new byte[(int) r[1]];
			for (long o = 0; o < r[1]; o += 0x100000) {
				int n = (int) Math.min(0x100000, r[1] - o);
				System.arraycopy(e.read(r[0] + o, n), 0, all, (int) o, n);
			}
			saved.add(all);
		}
		savedHeap = e.heap;
		savedAllocs = e.allocs.size();
		long tot = 0;
		for (long[] r : regions) {
			tot += r[1];
		}
		println("snapshot: " + regions.size() + " regions, " + tot + " bytes");
	}

	void restore() {
		for (int k = 0; k < regions.size(); k++) {
			long[] r = regions.get(k);
			byte[] all = saved.get(k);
			for (long o = 0; o < r[1]; o += 0x100000) {
				int n = (int) Math.min(0x100000, r[1] - o);
				e.write(r[0] + o, Arrays.copyOfRange(all, (int) o, (int) o + n));
			}
		}
		e.heap = savedHeap;
		while (e.allocs.size() > savedAllocs) {
			e.allocs.remove(e.allocs.size() - 1);
		}
	}

	static byte[] le(long val, int size) {
		byte[] b = new byte[size];
		for (int k = 0; k < size; k++) {
			b[k] = (byte) (val >> (8 * k));
		}
		return b;
	}

	@Override
	protected void run() throws Exception {
		List<String> a = new ArrayList<>(Arrays.asList(getScriptArgs()));
		e = new Emu(this, Paths.get(a.get(0)));
		byte[] data = Files.readAllBytes(Paths.get(a.get(1)));
		List<String> spec = Files.readAllLines(Paths.get(a.get(2)));
		// start-up stubs: graphics 0x6A0570, 0x6A08F0, trig tables 0x6AF560; DirectDraw parts of the look-record
		// loader 0x727660 (population.md)
		List<String> hooks = new ArrayList<>(List.of("6a0570:8:ecx", "6a08f0:0:0", "6af560:0:0", "727db0:0:1", "72e160:0:1", "5ce720:16:0",
			"5cee30:8:0"));
		hooks.addAll(a.subList(3, a.size()));
		List<String> rest = e.parseHooks(hooks);
		if (rest.contains("fbi53")) {
			// Older Emu helpers accept but ignore pc53. Stop after each x87
			// arithmetic operation of 0x4F5860, before its result is consumed.
			for (long pc : new long[] { 0x4f598d, 0x4f5995, 0x4f599f, 0x4f59a5 }) {
				fbi53.add(pc);
				e.bp(pc);
			}
			println("fbi53 active");
		}
		boolean verbose = rest.contains("v");

		// --- construct and load (EmuWeek.java) ---
		Map<Integer, byte[]> chunks = new HashMap<>();
		Map<Integer, Integer> pos = new HashMap<>();
		ByteBuffer bb = ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN);
		int count = bb.getInt(0), p = 4;
		for (int i = 0; i < count; i++) {
			int id = data[p] & 0xFF, size = bb.getInt(p + 5);
			chunks.put(id, Arrays.copyOfRange(data, p + 9, p + 9 + size));
			pos.put(id, 0);
			p += 9 + size;
		}
		int[] current = { -1 };
		for (long h : new long[] { 0x5f0f80, 0x5f1020, 0x5f11c0 }) {
			e.bp(h);
		}
		// run 32 B: the C++ static constructors (__cinit 0x76C610, Emu.cinit: both tables, allocations in the arena) run
		// by default, as at the real start-up; "nocinit" skips them (goldens made before run 32)
		boolean cinit = !rest.contains("nocinit");
		if (cinit) {
			e.cinit();
		}
		game = e.alloc(0x40000, 0x657d90);
		long name = e.allocString("save.bin");
		e.w32(0x7c0024, game);
		e.call(0x650ee0, game, 0);
		println("constructor: " + e.run(null));
		// Constants_load 0x72AED0 (Data\Constants.txt -> globals 0x9026F0..0x902B54) as at start-up; "noconst" leaves
		// them 0 (goldens made before run 9, e.g. the recruit cases of order_steps4_golden.rs)
		List<long[]> startup = new ArrayList<>();
		if (!rest.contains("noconst")) {
			startup.add(new long[] { 0x72aed0, 0 });
		}
		startup.add(new long[] { 0x5c1d80, 0 });
		startup.add(new long[] { 0x727660, 0x7b8 });
		for (long[] f : startup) {
			e.call(f[0], game + f[1]);
			println("start-up call " + Long.toHexString(f[0]) + ": " + e.run(null) + " EAX=" + Long.toHexString(e.reg("EAX")));
		}
		// run 32 B: the real people animation table (game +0x858) and vehicle sprite table (+0x940) as App_start_game
		// 0x72BA90 loads them (Sprites_load 0x5C2780, Emu.loadSprites); "nosprites" leaves both 0 (goldens made before run 32)
		if (!rest.contains("nosprites")) {
			e.loadSprites(game);
		}
		// run 32 B: the people / portrait tables 0x7C0018 from Heads.dat (Emu.loadHeads); run 33 B: by default, "noheads"
		// skips them (goldens made before run 33; "heads" is accepted and ignored)
		if (!rest.contains("noheads")) {
			e.loadHeads();
		}
		e.call(0x657d90, game, name);
		boolean ok = e.run(pc -> {
			long esp = e.reg("ESP");
			if (pc == 0x5f0f80) {
				e.ret(8, 1);
			} else if (pc == 0x5f1020) {
				int id = (int) (e.u32(esp + 4) & 0xFF);
				boolean found = chunks.containsKey(id);
				if (found) {
					current[0] = id;
				}
				e.ret(4, found ? 1 : 0);
			} else if (pc == 0x5f11c0) {
				long dst = e.u32(esp + 4), size = e.u32(esp + 8);
				byte[] c = chunks.get(current[0]);
				int at = current[0] < 0 ? 0 : pos.get(current[0]);
				if (c == null || at + size > c.length) {
					println("read past the end of chunk " + current[0]);
					return false;
				}
				e.write(dst, Arrays.copyOfRange(c, at, (int) (at + size)));
				pos.put(current[0], (int) (at + size));
				e.ret(8, 1);
			} else if (pc == GAME_RAND || pc == CRT_RAND) {
				e.emu.step(getMonitor());
			} else {
				return false;
			}
			return true;
		});
		println("loader: " + ok + " seed=" + (int) e.u32(SEED) + " heap=" + Long.toHexString(e.heap) + " game=" + Long.toHexString(game));
		// "Y<file>" (as EmuWeek.java / EmuMeet): door bytes of the look records (4 per look, doors.bin from
		// `DOORS_OUT=<path> cargo test -p sim --test run14_doors -- --ignored dump_doors_bin`) written to +10..+13 of each
		// 0x14-byte record of the table at game +0x7BC, before the snapshot (every case sees the real door table)
		for (String x : rest) {
			if (x.startsWith("Y")) {
				byte[] db = Files.readAllBytes(Paths.get(x.substring(1)));
				long tab = e.u32(game + 0x7bc);
				for (int k = 0; k * 4 < db.length; k++) {
					e.write(tab + k * 0x14L + 10, Arrays.copyOfRange(db, k * 4, k * 4 + 4));
				}
				println("doors written: " + db.length / 4 + " looks at " + Long.toHexString(tab));
			}
		}
		if (rest.contains("trig")) {
			writeTrigTables();
			println("trig tables written");
		}
		// run 30 J: "grids": the four 200 x 160 bit grids of Vehicle_route_slow 0x5F6880 (static objects 0x8007E0 ..
		// 0x800810: data, w, h, bytes; built by a static constructor the emulation never runs, so without this they are
		// all 0 and the search marks / tests its tiles at address 0 with width 0), set up as tools/routecase.py does
		if (rest.contains("grids") && !cinit) { // run 32 B: the static constructors already built them
			for (int i = 0; i < 4; i++) {
				long g = 0x8007e0L + 0x10 * i;
				println("grid " + i + " was " + Long.toHexString(e.u32(g)) + "," + e.u32(g + 4) + "," + e.u32(g + 8) + "," + e.u32(g + 12));
				e.w32(g, e.alloc(4000, 0));
				e.w32(g + 4, 200);
				e.w32(g + 8, 160);
				e.w32(g + 12, 4000);
			}
		}
		e.bp(GAME_RAND);
		e.bp(CRT_RAND);
		snapshot();
		// run 29 B: "P<addr hex>" probes (after the load): per hit the person at ECX (id +0x40, pos, +0xE..+0x11,
		// counter +0x44, anim +0x59, flags +0x64, head goal bytes 0..0x13)
		for (String r : rest) {
			if (r.matches("P[0-9a-fA-F]+")) {
				long pa = Long.parseLong(r.substring(1), 16);
				probes.add(pa);
				e.bp(pa);
			}
		}
		// run 30 J: "Q<addr hex>" seed probes: per hit "Q <pc> <type at ECX+0xA> <id> <seed>" (id: ECX+0x80 for
		// vehicles 0x08..0x0E, else +0x40), tools/tickdrawcase.py / tests/run30_tick_draws.rs
		for (String r : rest) {
			if (r.matches("Q[0-9a-fA-F]+")) {
				long pa = Long.parseLong(r.substring(1), 16);
				qprobes.add(pa);
				e.bp(pa);
			}
			// "W<id hex>": every draw of that object's tick (from a Q hit with its id to the next Q hit with another id)
			// as "D <seed before> <caller chain>"
			if (r.matches("W[0-9a-fA-F]+")) {
				watch.add(Long.parseLong(r.substring(1), 16));
			}
			// "L<addr hex>": while a "W" vehicle is traced, at that address the way-point queue at ECX (head +4, next
			// +0x10: kind, x, y, sub x, sub y, +8, dx, dy) and the first 8 stack arguments
			if (r.matches("L[0-9a-fA-F]+")) {
				long pa = Long.parseLong(r.substring(1), 16);
				lprobes.add(pa);
				e.bp(pa);
			}
			// run 34 J: "O<addr hex>": at that address the planning-order list at ECX (e.g. JobOrders_sort 0x6E78A0;
			// "J" is Emu's jump option)
			if (r.matches("O[0-9a-fA-F]+")) {
				long pa = Long.parseLong(r.substring(1), 16);
				jprobes.add(pa);
				e.bp(pa);
			}
			// run 34 J: "X<addr hex>": at that address "X <pc> seed=<seed> ecx=<ECX> at=<0x20 bytes at ECX> a1=<[ESP+4]>
			// a2=<[ESP+8]> ret=<return address>" (e.g. the snap 0x60DCC0 / 0x60B040 on a position, Tile_controller_gang)
			if (r.matches("X[0-9a-fA-F]+")) {
				long pa = Long.parseLong(r.substring(1), 16);
				xprobes.add(pa);
				e.bp(pa);
			}
			// run 34 J: "G<addr hex>": at that address the BitGrid {data, w, h, bytes} at the first stack argument (e.g.
			// GangPlan_block_orders 0x6753B0): "G <pc> seed=<seed> <w>x<h>:<set cells>:<all cells x,y;>"
			if (r.matches("G[0-9a-fA-F]+")) {
				long pa = Long.parseLong(r.substring(1), 16);
				gprobes.add(pa);
				e.bp(pa);
			}
		}
		// run 34 D: without "v" and "W" (no caller chains, no per-draw trace) the JIT counts the game rand() draws
		// itself (EmuJit.countHits), without a breakpoint stop per draw; "drawstops" keeps the breakpoint
		if (!verbose && watch.isEmpty() && e.emu instanceof EmuJit && !rest.contains("drawstops")) {
			e.emu.clearBreakpoint(toAddr(GAME_RAND));
			((EmuJit) e.emu).countHits(GAME_RAND);
			countDraws = true;
		}

		// run 30 L: "R<addr hex>" caller probes: per hit "R <pc> ret=<return address> ecx=<ECX>"
		for (String r : rest) {
			if (r.matches("R[0-9a-fA-F]+")) {
				long pa = Long.parseLong(r.substring(1), 16);
				rprobes.add(pa);
				e.bp(pa);
			}
		}

		String cname = null;
		boolean replay = false;
		long func = 0, thisPtr = 0;
		List<Long> args = new ArrayList<>();
		List<String[]> reads = new ArrayList<>();
		for (String line : spec) {
			line = line.trim();
			if (line.isEmpty() || line.startsWith("#")) {
				continue;
			}
			String[] t = line.split("\\s+");
			try {
			switch (t[0]) {
			case "case":
				restore();
				vars.clear();
				replay = false;
				hold = 0x12345678L;
				cname = t[1];
				func = 0;
				thisPtr = 0;
				args.clear();
				reads.clear();
				break;
			case "let":
				vars.put(t[1], expr(t[2]));
				break;
			case "tile": {
				// "tile <name> <x> <y>" (decimal): the tile object Map_tile_at 0x664D50 returns (EmuWeek "M")
				int mx = Integer.parseInt(t[2]), my = Integer.parseInt(t[3]);
				long bw = e.u32(game + 0x2c8);
				long blk = e.u32(e.u32(game) + ((my / 5) * bw + mx / 5) * 4);
				vars.put(t[1], e.u32(blk + ((mx % 5) * 5 + my % 5) * 4));
				break;
			}
			case "tlist": {
				// "tlist <x0> <y0> <x1> <y1> [label]" (decimal, inclusive): every non-empty tile entity list (tile +0x20, next
				// +0x14) as "tl x y type:gid:x,y,sx,sy ..." head first (run 29 I, tests/run29_tile_order.rs); with a label
				// first a line "tlist <label> seed=<hex>" (run 30 C: several dumps in one case, tests/run30_tile_lists.rs)
				long bw = e.u32(game + 0x2c8), bh = e.u32(game + 0x2cc);
				if (t.length > 5) {
					println("tlist " + t[5] + " seed=" + Long.toHexString(e.u32(SEED)));
				}
				for (int my = Integer.parseInt(t[2]); my <= Integer.parseInt(t[4]) && my < bh * 5; my++) {
					for (int mx = Integer.parseInt(t[1]); mx <= Integer.parseInt(t[3]) && mx < bw * 5; mx++) {
						long blk = e.u32(e.u32(game) + ((my / 5) * bw + mx / 5) * 4);
						if (blk == 0) continue;
						long tl = e.u32(blk + ((mx % 5) * 5 + my % 5) * 4);
						if (tl == 0) continue;
						long n = e.u32(tl + 0x20);
						if (n == 0) continue;
						StringBuilder sb = new StringBuilder("tl " + mx + " " + my);
						for (int k = 0; k < 5000 && n != 0; k++, n = e.u32(n + 0x14)) {
							byte[] pb = e.read(n + 4, 6);
							int ty = e.read(n + 0xa, 1)[0] & 0xff;
							// the game id +0x40 only for the people (type >= 0x10; vehicles / markers have none there); run 30 C:
							// the trucks / cars / trams (0x0C..0x0E) their vehicle id +0x80
							sb.append(" ").append(Integer.toHexString(ty)).append(":").append(ty >= 0x10 ? Long.toHexString(e.u32(n + 0x40))
								: ty >= 0x0c && ty <= 0x0e ? Long.toHexString(e.u32(n + 0x80)) : "-").append(":").append((short) ((pb[0] & 0xff) | (pb[1] << 8)))
								.append(",").append((short) ((pb[2] & 0xff) | (pb[3] << 8))).append(",").append(pb[4] & 0xff).append(",").append(pb[5] & 0xff);
						}
						println(sb.toString());
					}
				}
				break;
			}
			case "nodraws":
				// run 32 A: no breakpoint on the game rand() (each hit stops and restarts the emulator: about 476 000 per
				// slow tick); the seed probes read the seed from memory, so the "Q" goldens are the same; "W" needs it
				e.emu.clearBreakpoint(toAddr(GAME_RAND));
				if (countDraws) {
					((EmuJit) e.emu).uncount(GAME_RAND);
					countDraws = false;
				}
				break;
			case "prof": {
				// run 32 A: "prof" samples the emulated pc every millisecond (a daemon thread) until "profdump", which
				// prints the 40 functions with the most samples ("prof <samples> <entry> <name>")
				profCounts = new java.util.concurrent.ConcurrentHashMap<>();
				final Map<Long, Integer> pc0 = profCounts;
				Thread th = new Thread(() -> {
					while (profCounts == pc0) {
						try {
							pc0.merge(e.emu.getExecutionAddress().getOffset(), 1, Integer::sum);
							Thread.sleep(1);
						} catch (Throwable ex) {
							// a sample during a register write
						}
					}
				});
				th.setDaemon(true);
				th.start();
				break;
			}
			case "profdump": {
				Map<Long, Integer> pc0 = profCounts;
				profCounts = null;
				Map<String, Integer> per = new HashMap<>();
				for (Map.Entry<Long, Integer> x : pc0.entrySet()) {
					Function f = getFunctionContaining(toAddr(x.getKey()));
					per.merge(f == null ? Long.toHexString(x.getKey()) : f.getEntryPoint() + " " + f.getName(), x.getValue(), Integer::sum);
				}
				per.entrySet().stream().sorted((u, v) -> v.getValue() - u.getValue()).limit(40)
					.forEach(x -> println("prof " + x.getValue() + " " + x.getKey()));
				break;
			}
			case "savestate":
			case "loadstate": {
				// run 32 A: "savestate <file>" writes the emulated state (the exe's writable blocks, heap, TEB, stack, heap
				// pointer, allocation list, CRT rand state) to a file; "loadstate <file>" (after "case") puts it back, so a
				// later run continues from there (tools/tickdrawcase.py: ticks k+1..n without re-running ticks 1..k)
				List<long[]> rg = new ArrayList<>();
				for (MemoryBlock b : getCurrentProgram().getMemory().getBlocks()) {
					if (b.isWrite() && b.getStart().getOffset() >= 0x400000 && b.getStart().getOffset() < 0x10000000L) {
						rg.add(new long[] { b.getStart().getOffset(), b.getSize() });
					}
				}
				rg.add(new long[] { Emu.TEB, 0x1000 });
				rg.add(new long[] { Emu.STACK_TOP - 0x100000, 0x100010 });
				try { // the start-up arena of run 32 B (static constructors, sprite tables), when the Emu has one
					long top = Emu.class.getDeclaredField("arenaTop").getLong(e);
					if (top > 0x40000000L) {
						rg.add(new long[] { 0x40000000L, top - 0x40000000L });
					}
				} catch (NoSuchFieldException ex) {
					// an Emu without the arena
				}
				if (t[0].equals("savestate")) {
					rg.add(new long[] { 0x10000000L, e.heap - 0x10000000L });
					try (java.io.DataOutputStream o = new java.io.DataOutputStream(new java.io.BufferedOutputStream(
						new java.util.zip.GZIPOutputStream(new java.io.FileOutputStream(t[1]), 1 << 20), 1 << 20))) {
						o.writeLong(e.heap);
						o.writeLong(hold);
						o.writeInt(e.allocs.size());
						for (long[] x : e.allocs) {
							o.writeLong(x[0]);
							o.writeLong(x[1]);
							o.writeLong(x[2]);
						}
						o.writeInt(rg.size());
						for (long[] r : rg) {
							o.writeLong(r[0]);
							o.writeLong(r[1]);
							for (long q = 0; q < r[1]; q += 0x100000) {
								o.write(e.read(r[0] + q, (int) Math.min(0x100000, r[1] - q)));
							}
						}
					}
					println("savestate " + t[1] + " heap=" + Long.toHexString(e.heap) + " seed=" + Long.toHexString(e.u32(SEED)));
				} else {
					try (java.io.DataInputStream in = new java.io.DataInputStream(new java.io.BufferedInputStream(
						new java.util.zip.GZIPInputStream(new java.io.FileInputStream(t[1]), 1 << 20), 1 << 20))) {
						e.heap = in.readLong();
						hold = in.readLong();
						e.allocs.clear();
						for (int k = in.readInt(); k > 0; k--) {
							e.allocs.add(new long[] { in.readLong(), in.readLong(), in.readLong() });
						}
						for (int k = in.readInt(); k > 0; k--) {
							long at = in.readLong(), len = in.readLong();
							for (long q = 0; q < len; q += 0x100000) {
								byte[] buf = new byte[(int) Math.min(0x100000, len - q)];
								in.readFully(buf);
								e.write(at + q, buf);
							}
						}
					}
					println("loadstate " + t[1] + " heap=" + Long.toHexString(e.heap) + " seed=" + Long.toHexString(e.u32(SEED)));
				}
				break;
			}
			case "gamesave": {
				final long SEL = 0x5f1020, RD = 0x5f11c0, WR = 0x5f1220, CRE = 0x5f1050, SAVEF = 0x5f1000, OPEN = 0x5f0f80;
				for (long hk : new long[] { SEL, RD, WR, CRE, SAVEF, OPEN }) {
					e.bp(hk);
				}
				Map<Integer, java.io.ByteArrayOutputStream> written = new TreeMap<>();
				int[] cur = { -1 };
				boolean[] saved = { false };
				long sname = e.allocString("week.bin");
				e.call(0x65d320, game, sname);
				boolean gok = e.run(pc -> {
					long esp = e.reg("ESP");
					if (pc == OPEN) {
						e.ret(8, 1);
					} else if (pc == SEL || pc == CRE) {
						int id = (int) (e.u32(esp + 4) & 0xFF);
						cur[0] = id;
						written.computeIfAbsent(id, k -> new java.io.ByteArrayOutputStream());
						e.ret(4, 1);
					} else if (pc == WR) {
						long src2 = e.u32(esp + 4), size = e.u32(esp + 8);
						written.computeIfAbsent(cur[0], k -> new java.io.ByteArrayOutputStream()).write(e.read(src2, (int) size), 0, (int) size);
						e.ret(8, 1);
					} else if (pc == RD) {
						println("gamesave: a read at " + Long.toHexString(e.u32(esp)));
						return false;
					} else if (pc == SAVEF) {
						// EmuWeekSaveLoop: stub the file save (the container is captured through SEL / CRE / WR) and let
						// `Game_save` return, so the case goes on: ticks can follow a checkpoint (a multi-week ticked
						// chain). EmuWeekSave.java stops the case here instead.
						saved[0] = true;
						e.ret(0, 1);
					} else if (pc == CRT_RAND) {
						hold = (hold * 214013L + 2531011L) & 0xFFFFFFFFL;
						e.ret(0, (hold >> 16) & 0x7FFF);
					} else if (pc == GAME_RAND) {
						e.emu.step(getMonitor());
					} else {
						return false;
					}
					return true;
				});
				int[] order = { 25, 24, 23, 22, 21, 20, 19, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 18 };
				java.io.ByteArrayOutputStream f = new java.io.ByteArrayOutputStream();
				f.write(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(0, written.size()).array());
				for (int id : order) {
					java.io.ByteArrayOutputStream c = written.get(id);
					if (c == null) {
						continue;
					}
					byte[] d = c.toByteArray();
					ByteBuffer hd = ByteBuffer.allocate(9).order(ByteOrder.LITTLE_ENDIAN);
					hd.put(0, (byte) id).putInt(1, 0).putInt(5, d.length);
					f.write(hd.array());
					f.write(d);
				}
				Files.write(Paths.get(line.trim().substring(9).trim()), f.toByteArray());
				println("gamesave " + line.trim().substring(9).trim() + " reached=" + saved[0] + " run=" + gok + " chunks=" + written.keySet() + " seed=" + Long.toHexString(e.u32(SEED)));
				break;
			}
			case "replay":
				// Opt in to live replay. Thread-local CRT state is not in the save.
				hold = Long.parseUnsignedLong(t[1], 16);
				replay = true;
				replayState("load");
				break;
			case "stopending":
				if (e.read(game + 0x16d0, 1)[0] != 0) {
					println("replay ending " + (e.read(game + 0x16d0, 1)[0] & 255));
					e.emu.dispose();
					return;
				}
				break;
			case "street":
			case "pre": {
				// 'street speed' runs to the actual flag. 0 leaves speed under game
				// control, 1..10 requests that speed before EACH tick on both sides.
				boolean street = t[0].equals("street");
				int speed = street ? Integer.parseInt(t[1]) : 0;
				if (street) {
					if (!replay || speed < 0 || speed > 10 || e.u32(game + 0x16e8) != 0)
						throw new IllegalArgumentException("bad street setup");
					t = new String[] { "pre", "663ef0", "g" };
				}
				// "pre <func hex> <this expr> [arg ...]": a set-up call (draws not counted)
				long[] pa = new long[t.length - 3];
				for (int k = 3; k < t.length; k++) {
					pa[k - 3] = expr(t[k]);
				}
				int ticks = 0;
				do {
					if (street && ++ticks > 25000) throw new IllegalStateException("no week boundary");
					if (speed != 0) e.write(game + 0x16d8, le(speed, 1));
					e.call(Long.parseLong(t[1], 16), expr(t[2]), pa);
					boolean pok = e.run(pc -> {
						if (probe(pc)) return true;
						if (pc == CRT_RAND) {
							// as in "end": the CRT rand() from hold (the pre-calls' speeches run the same state on)
							hold = (hold * 214013L + 2531011L) & 0xFFFFFFFFL;
							e.ret(0, (hold >> 16) & 0x7FFF);
							return true;
						}
						if (pc == GAME_RAND) {
							if (tracing) {
								println("D " + Long.toHexString(e.u32(SEED)) + chain(10));
							}
							e.emu.step(getMonitor());
							return true;
						}
						return false;
					});
					if (!pok) {
						println("pre-call " + t[1] + " failed");
						if (replay) throw new IllegalStateException("incomplete replay");
					}
					if (replay) replayState(t[1]);
				} while (street && e.u32(game + 0x16e8) == 0);
				break;
			}
			case "fill": {
				// "fill <expr> <hex bytes>"
				String hx = t[2];
				byte[] fb = new byte[hx.length() / 2];
				for (int k = 0; k < fb.length; k++) {
					fb[k] = (byte) Integer.parseInt(hx.substring(2 * k, 2 * k + 2), 16);
				}
				e.write(expr(t[1]), fb);
				break;
			}
			case "func":
				func = Long.parseLong(t[1], 16);
				break;
			case "limit":
				// "limit <seconds>": wall-clock limit for the call of every following case (0 = none)
				limitSec = Double.parseDouble(t[1]);
				break;
			case "this":
				thisPtr = expr(t[1]);
				break;
			case "arg":
				args.add(expr(t[1]));
				break;
			case "seed":
				e.w32(SEED, Long.parseLong(t[1], 16));
				break;
			case "wm": {
				// "wm <expr> <and hex> <or hex>": dword = (dword & and) | or (e.g. the life bits of +0x24)
				long at = expr(t[1]);
				long v = (e.u32(at) & Long.parseUnsignedLong(t[2], 16)) | Long.parseUnsignedLong(t[3], 16);
				e.write(at, le(v, 4));
				break;
			}
			case "w": {
				long at = expr(t[1]);
				long v = t[2].startsWith("@") || t[2].startsWith("$") || t[2].startsWith("#") || t[2].startsWith("g") ? expr(t[2])
					: Long.parseUnsignedLong(t[2], 16);
				e.write(at, le(v, Integer.parseInt(t[3])));
				break;
			}
			case "read":
			case "goals":
			case "tree":
			case "plans":
			case "plansx":
			case "who":
			case "mk":
				reads.add(t);
				break;
			case "readpre": {
				// as "read", printed now (before the call) as "pre <expr> = ..."
				byte[] b = e.read(expr(t[1]), Integer.parseInt(t[2]));
				StringBuilder sb = new StringBuilder("pre " + t[1] + " =");
				for (byte x : b) {
					sb.append(" ").append(x & 0xFF);
				}
				println(sb.toString());
				break;
			}
			case "end": {
				int[] n = new int[2];
				Map<String, Integer> per = new TreeMap<>();
				e.call(func, thisPtr, args.stream().mapToLong(Long::longValue).toArray());
				e.divZero = 0;
				long hits0 = countDraws ? ((EmuJit) e.emu).hits(GAME_RAND) : 0;
				e.deadline = limitSec > 0 ? System.nanoTime() + (long) (limitSec * 1e9) : 0;
				boolean ok2 = e.run(pc -> {
					if (probe(pc)) return true;
					if (pc == GAME_RAND) {
						per.merge(chain(4), 1, Integer::sum);
						n[0]++;
					} else if (pc == CRT_RAND) {
						// the CRT rand() needs the thread data (TlsGetValue): computed here from hold
						n[1]++;
						hold = (hold * 214013L + 2531011L) & 0xFFFFFFFFL;
						e.ret(0, (hold >> 16) & 0x7FFF);
						return true;
					} else {
						return false;
					}
					e.emu.step(getMonitor());
					return true;
				});
				e.deadline = 0;
				if (countDraws) {
					n[0] += (int) (((EmuJit) e.emu).hits(GAME_RAND) - hits0);
				}
				// the return value, for reads after the call ("read $eax+40 4": the returned object's id)
				vars.put("eax", e.reg("EAX"));
				if (e.timedOut) {
					println("case " + cname + " TIMEOUT after " + limitSec + " s");
				}
				println("case " + cname + " ok=" + ok2 + " this=" + Long.toHexString(thisPtr) + " draws=" + n[0] + " crt=" + n[1] + " hold=" + Long.toHexString(hold) + " seed="
					+ Long.toHexString(e.u32(SEED)) + " divzero=" + e.divZero);
				if (verbose) {
					for (Map.Entry<String, Integer> x : per.entrySet()) {
						println("  draws " + x.getValue() + " x" + x.getKey());
					}
				}
				for (String[] r : reads) {
					if (r[0].equals("mk")) {
						marker(r[1], expr(r[2]));
						continue;
					}
					if (r[0].equals("who")) {
						who(r[1], expr(r[2]));
						continue;
					}
					if (r[0].equals("tree")) {
						tree(r[1], expr(r[2]));
						continue;
					}
					if (r[0].equals("plans") || r[0].equals("plansx")) {
						plans(r[1], expr(r[2]), r[0].equals("plansx"));
						continue;
					}
					if (r[0].equals("goals")) {
						long list = expr(r[2]);
						int max = Integer.parseInt(r[3]);
						println("goals " + r[1] + " = " + (short) e.u32(list + 4));
						long node = e.u32(list + 8);
						for (int k = 0; k < max && node != 0; k++) {
							StringBuilder sg = new StringBuilder("goal " + r[1] + " " + k + " =");
							for (byte x : e.read(node, 0x28)) {
								sg.append(" ").append(x & 0xFF);
							}
							println(sg.toString());
							node = e.u32(node + 0x20);
						}
						continue;
					}
					byte[] b = e.read(expr(r[1]), Integer.parseInt(r[2]));
					StringBuilder sb = new StringBuilder("read " + r[1] + " =");
					for (byte x : b) {
						sb.append(" ").append(x & 0xFF);
					}
					println(sb.toString());
				}
				break;
			}
			default:
				println("unknown command " + line);
				return;
			}
			} catch (Exception ex) {
				println("error in case " + cname + " at '" + line + "': " + ex);
				// run 34 J: where (the first frames)
				StackTraceElement[] st = ex.getStackTrace();
				for (int k = 0; k < Math.min(6, st.length); k++) {
					println("  at " + st[k]);
				}
				println("  emulated pc " + Long.toHexString(e.emu.getExecutionAddress().getOffset()));
				if (replay) throw ex;
			}
		}
		e.emu.dispose();
	}

	void replayState(String op) throws Exception {
		println("replay " + op + " seed=" + Long.toHexString(e.u32(SEED)) + " crt=" + Long.toHexString(hold)
			+ " time=" + e.u32(game + 0x16dc) + " end=" + e.u32(game + 0x16e8)
			+ " ids=" + e.u32(game + 0x16f4));
	}

	void person(String label, String path, long p) throws Exception {
		int kind = e.read(p + 0xa, 1)[0] & 0xff;
		long life = e.u32(p + 0x24) & 0x38000000L;
		long bc = e.u32(p + 0xbc), c0 = e.u32(p + 0xc0), m = e.u32(p + 0x68);
		StringBuilder sb = new StringBuilder("p " + label + " " + path + " gid=" + Long.toHexString(e.u32(p + 0x40)) + " k=" + Integer.toHexString(kind)
			+ " life=" + Long.toHexString(life) + " f84=" + Long.toHexString(e.u32(p + 0x84) & 0x1f0ff)
			+ " bc=" + (bc == 0 ? "-" : Long.toHexString(e.u32(bc + 0x40))) + " c0=" + (c0 == 0 ? "-" : Long.toHexString(e.u32(c0 + 0x40))));
		if (m != 0) {
			sb.append(" m=" + Long.toHexString(e.u32(m + 0x20)) + "/" + e.u32(m + 0x34) + "/" + e.u32(m + 0x54) + "/" + Long.toHexString(e.u32(m + 0x8c))
				+ "/" + (short) e.u32(m + 4) + "," + (short) e.u32(m + 6) + "," + (e.read(m + 8, 1)[0] & 0xff) + "," + (e.read(m + 9, 1)[0] & 0xff)
				+ "/" + Long.toHexString(e.u32(m)) + "/" + (e.u32(m + 0x68) == 0 ? "-" : Long.toHexString(e.u32(e.u32(m + 0x68) + 0x40))));
			StringBuilder ml = new StringBuilder();
			for (long n = e.u32(m + 0x28), k = 0; n != 0 && k < 40; n = e.u32(n + 4), k++) {
				long o = e.u32(n);
				ml.append(o == 0 ? "0" : Long.toHexString(e.u32(o + 0x40)) + ":" + Integer.toHexString(e.read(o + 0xa, 1)[0] & 0xff)).append(",");
			}
			sb.append(" mp=" + ml);
		} else {
			sb.append(" m=-");
		}
		if (kind == 0x12 || kind == 0x14) {
			long b8 = e.u32(p + 0xb8);
			sb.append(" b8=" + (b8 == 0 ? "-" : kind == 0x14 ? Long.toHexString(e.u32(b8 + 0x40)) : "car"));
			if (kind == 0x14) {
				sb.append(" b4=" + (e.u32(p + 0xb4) == 0 ? "-" : "car"));
			}
		}
		if (kind == 0x1c || kind == 0x1f) {
			sb.append(" b150=" + Long.toHexString(e.u32(p + 0x150) & 0x1f) + " 154=" + (e.u32(p + 0x154) == 0 ? "-" : "car"));
		}
		long o = e.u32(p + 0x54);
		if (o != 0) {
			sb.append(" o=" + Integer.toHexString(e.read(o + 0x10, 1)[0] & 0xff) + "/" + Long.toHexString(e.u32(o + 0xc) & 0xffff) + "/" + (short) e.u32(o + 4)
				+ "/" + (short) e.u32(o + 0x14) + "," + (short) e.u32(o + 0x16) + "," + (e.read(o + 0x18, 1)[0] & 0xff) + "," + (e.read(o + 0x19, 1)[0] & 0xff));
			long gl = o + 0x54;
			StringBuilder gk = new StringBuilder();
			long node = e.u32(gl + 8);
			for (int k = 0; k < 24 && node != 0; k++) {
				byte[] g = e.read(node, 0x28);
				gk.append(Integer.toHexString(g[5] & 0xff));
				if ((g[5] & 0xff) == 2) {
					gk.append("@" + (short) ((g[0xc] & 0xff) | (g[0xd] << 8)) + "," + (short) ((g[0xe] & 0xff) | (g[0xf] << 8)) + "," + (g[0x10] & 0xff) + "," + (g[0x11] & 0xff));
				}
				gk.append(";");
				node = e.u32(node + 0x20);
			}
			sb.append(" gl=" + (short) e.u32(gl + 4) + ":" + gk);
		} else {
			sb.append(" o=-");
		}
		// the order queue +0x88: head +4, current +8, count +0xC
		sb.append(" q=" + e.u32(p + 0x94));
		sb.append(" qt=" + queue(p + 0x88));
		if (kind == 0x1c || kind == 0x1f) {
			sb.append(" q140=" + e.u32(p + 0x14c));
		}

		sb.append(" pos=" + (short) e.u32(p + 4) + "," + (short) e.u32(p + 6) + "," + (e.read(p + 8, 1)[0] & 0xff) + "," + (e.read(p + 9, 1)[0] & 0xff));
		println(sb.toString());
	}

	final Set<Long> probes = new HashSet<>();
	boolean facingOnce = true;

	final Set<Long> qprobes = new HashSet<>();
	final Set<Long> watch = new HashSet<>();
	boolean tracing;
	/** Run 34 D: the game rand() draws are counted by EmuJit (no breakpoint on GAME_RAND). */
	boolean countDraws;
	/** run 32 A "prof": pc samples (null when not sampling). */
	volatile Map<Long, Integer> profCounts;

	final Set<Long> rprobes = new HashSet<>();

	final Set<Long> lprobes = new HashSet<>();

	final Set<Long> jprobes = new HashSet<>();

	/** Run 34 J: the planning orders (GangPlan_new_order 0x6751F0, 0x58 bytes) of the list at `lst` (head +0, count
	 * +0xC; node +0 order, +4 next): "J <pc> n=<count> seed=<seed>", then per order "jo <k> node=<+4> t=<+0x14>
	 * m=<+0x15> pos=<+0x18 x,y,sx,sy> bonus=<+0x54> area=<w>x<h>:<set cells>:<first cells> raw=<+0x00..+0x58>"
	 * (area BitGrid +0x2C {data, w, h, bytes}, cells row by row MSB first). */
	void jobOrders(long pc, long lst) throws Exception {
		println("J " + Long.toHexString(pc) + " n=" + e.u32(lst + 0xc) + " seed=" + Long.toHexString(e.u32(SEED)));
		int k = 0;
		for (long n = e.u32(lst); n != 0 && k < 300; n = e.u32(n + 4), k++) {
			long o = e.u32(n);
			if (o == 0) {
				println("jo " + k + " null");
				continue;
			}
			byte[] b = e.read(o, 0x58);
			StringBuilder sb = new StringBuilder("jo " + k + " node=" + (int) e.u32(o + 4) + " t=" + Integer.toHexString(b[0x14] & 0xff) + " m=" + (b[0x15] & 0xff)
				+ " pos=" + (short) ((b[0x18] & 0xff) | (b[0x19] << 8)) + "," + (short) ((b[0x1a] & 0xff) | (b[0x1b] << 8)) + "," + (b[0x1c] & 0xff) + "," + (b[0x1d] & 0xff)
				+ " bonus=" + (int) e.u32(o + 0x54));
			long gd = e.u32(o + 0x2c), gw = e.u32(o + 0x30), gh = e.u32(o + 0x34), gb = e.u32(o + 0x38);
			sb.append(" area=").append(gw).append("x").append(gh);
			if (gd != 0 && gb > 0 && gb < 0x10000) {
				byte[] g = e.read(gd, (int) gb);
				int cnt = 0;
				StringBuilder cells = new StringBuilder();
				for (int i = 0; i < gb * 8 && gw > 0; i++) {
					if ((g[i >> 3] & (0x80 >> (i & 7))) != 0) {
						if (cnt < 12) cells.append(i % gw).append(",").append(i / gw).append(";");
						cnt++;
					}
				}
				sb.append(":").append(cnt).append(":").append(cells);
			}
			sb.append(" raw=");
			for (byte x : b) sb.append(String.format("%02x", x & 0xff));
			println(sb.toString());
		}
	}

	final Set<Long> gprobes = new HashSet<>();

	final Set<Long> xprobes = new HashSet<>();
	final Set<Long> fbi53 = new HashSet<>();

	// __setdefaultprecision (0x770450) selects a 53-bit significand. Ghidra
	// retains all 64 significand bits in ST0. Round ties to even while
	// preserving the x87 sign and exponent. This routine's operands are
	// finite and normal or zero (integer ratios and bounded byte values).
	static BigInteger round53(BigInteger v) {
		int tail = v.intValue() & 0x7ff;
		BigInteger rounded = v.shiftRight(11);
		if (tail > 0x400 || (tail == 0x400 && rounded.testBit(0))) {
			rounded = rounded.add(BigInteger.ONE);
			// Carry into the exponent restores the explicit leading one.
			rounded = rounded.setBit(52);
		}
		return rounded.shiftLeft(11);
	}

	boolean probe(long pc) throws Exception {
		if (fbi53.contains(pc)) {
			e.emu.writeRegister("ST0", round53(e.emu.readRegister("ST0")));
			e.emu.step(getMonitor());
			return true;
		}
		if (xprobes.contains(pc)) {
			long c = e.reg("ECX"), sp = e.reg("ESP");
			StringBuilder sb = new StringBuilder("X " + Long.toHexString(pc) + " seed=" + Long.toHexString(e.u32(SEED)) + " ecx=" + Long.toHexString(c) + " at=");
			if (c > 0x10000 && c < 0x80000000L) {
				for (byte x : e.read(c, 0x20)) sb.append(String.format("%02x", x & 0xff));
			}
			sb.append(" a1=" + Long.toHexString(e.u32(sp + 4)) + " a2=" + Long.toHexString(e.u32(sp + 8)) + " ret=" + Long.toHexString(e.u32(sp)));
			// run 34 U: the other registers
			sb.append(" ebx=" + Long.toHexString(e.reg("EBX")) + " esi=" + Long.toHexString(e.reg("ESI")) + " edi=" + Long.toHexString(e.reg("EDI")));
			println(sb.toString());
			e.emu.step(getMonitor());
			return true;
		}
		if (gprobes.contains(pc)) {
			long gp = e.u32(e.reg("ESP") + 4);
			long gd = e.u32(gp), gw = e.u32(gp + 4), gh = e.u32(gp + 8), gb = e.u32(gp + 0xc);
			StringBuilder sb = new StringBuilder("G " + Long.toHexString(pc) + " seed=" + Long.toHexString(e.u32(SEED)) + " " + gw + "x" + gh);
			if (gd != 0 && gb > 0 && gb < 0x10000 && gw > 0) {
				byte[] g = e.read(gd, (int) gb);
				int cnt = 0;
				StringBuilder cells = new StringBuilder();
				for (int i = 0; i < gb * 8; i++) {
					if ((g[i >> 3] & (0x80 >> (i & 7))) != 0) {
						cells.append(i % gw).append(",").append(i / gw).append(";");
						cnt++;
					}
				}
				sb.append(":").append(cnt).append(":").append(cells);
			}
			println(sb.toString());
			e.emu.step(getMonitor());
			return true;
		}
		if (jprobes.contains(pc)) {
			jobOrders(pc, e.reg("ECX"));
			e.emu.step(getMonitor());
			return true;
		}
		if (lprobes.contains(pc)) {
			if (tracing) {
				long esp = e.reg("ESP");
				StringBuilder sb = new StringBuilder("L " + Long.toHexString(pc) + " args=");
				for (int k = 1; k <= 8; k++) {
					long v = e.u32(esp + 4 * k);
					sb.append(Long.toHexString(v));
					if (v >= 0x0f000000L && v < 0x10000000L) {
						// a stack pointer: the 8 bytes there
						sb.append("[");
						for (byte x : e.read(v, 8)) sb.append(String.format("%02x", x & 0xff));
						sb.append("]");
					}
					sb.append(k < 8 ? "," : " q=");
				}
				long n = e.u32(e.reg("ECX") + 4);
				for (int k = 0; k < 200 && n != 0; k++, n = e.u32(n + 0x10)) {
					byte[] b = e.read(n, 12);
					sb.append(" (").append(b[0]).append(",").append((short) ((b[2] & 0xff) | (b[3] << 8))).append(",").append((short) ((b[4] & 0xff) | (b[5] << 8)))
						.append(",").append(b[6] & 0xff).append(",").append(b[7] & 0xff).append(",").append((b[8] & 0xff) | ((b[9] & 0xff) << 8)).append(",").append(b[10]).append(",").append(b[11]).append(")");
				}
				println(sb.toString());
			}
			e.emu.step(getMonitor());
			return true;
		}
		if (rprobes.contains(pc)) {
			println("R " + Long.toHexString(pc) + " ret=" + Long.toHexString(e.u32(e.reg("ESP"))) + " ecx=" + Long.toHexString(e.reg("ECX")));
			e.emu.step(getMonitor());
			return true;
		}
		if (qprobes.contains(pc)) {
			long p = e.reg("ECX");
			int ty = p > 0x10000 && p < 0x80000000L ? e.read(p + 0xa, 1)[0] & 0xff : 0xff;
			long id = ty == 0xff ? 0 : e.u32(p + (ty >= 0x08 && ty <= 0x0e ? 0x80 : 0x40));
			println("Q " + Long.toHexString(pc) + " " + Integer.toHexString(ty) + " " + Long.toHexString(id) + " " + Long.toHexString(e.u32(SEED)));
			tracing = watch.contains(id) && ty != 0xff;
			e.emu.step(getMonitor());
			return true;
		}
		if (!probes.contains(pc)) {
			return false;
		}
		long p = e.reg("ECX");
		StringBuilder sb = new StringBuilder("P " + Long.toHexString(pc) + " ecx=" + Long.toHexString(p));
		if (p > 0x10000) {
			byte[] b = e.read(p, 0x68);
			sb.append(" id=" + Long.toHexString(e.u32(p + 0x40)) + " pos=" + (short) e.u32(p + 4) + "," + (short) e.u32(p + 6) + "," + (b[8] & 0xff) + "," + (b[9] & 0xff)
				+ " dir=" + (b[0xe] & 0xff) + " fr=" + (b[0xf] & 0xff) + " d2=" + (b[0x10] & 0xff) + " act=" + (b[0x11] & 0xff) + " cnt=" + (b[0x44] & 0xff)
				+ " anim=" + (b[0x59] & 0xff) + " body=" + (b[0x58] & 0xff) + " fl=" + Long.toHexString(e.u32(p + 0x64)) + " life=" + Long.toHexString(e.u32(p + 0x24)));
			long at = e.u32(game + 0x858);
			if (at != 0) {
				long ae = at + (b[0x59] & 0xff) * 0xc;
				long de = e.u32(ae + 8) + (b[0xe] & 0xff) * 0x10;
				sb.append(" at=" + Long.toHexString(at) + " dirs=" + (e.read(ae + 4, 1)[0] & 0xff) + " frames=" + (e.read(de + 4, 1)[0] & 0xff)
					+ " steps=" + Long.toHexString(e.u32(de + 0xc)));
			}
			long o = e.u32(p + 0x54);
			if (o != 0) {
				// run 30 J: the order's type +0x10 and flags +0x0C
				sb.append(" ot=" + Integer.toHexString(e.read(o + 0x10, 1)[0] & 0xff) + " of=" + Integer.toHexString((int) (e.u32(o + 0xc) & 0xffff)));
				long node = e.u32(o + 0x54 + 8);
				if (node != 0) {
					byte[] g = e.read(node, 0x14);
					sb.append(" g=");
					for (byte x : g) sb.append(String.format("%02x", x & 0xff));
				}
			}
		}
		if (facingOnce) {
			facingOnce = false;
			StringBuilder fb = new StringBuilder(" facing948=");
			for (byte x : e.read(game + 0x948, 0x12)) fb.append(String.format("%02x", x & 0xff));
			sb.append(fb);
		}
		println(sb.toString());
		e.emu.step(getMonitor());
		return true;
	}

	void walk(String label, String path, long list) throws Exception {
		int k = 0;
		for (long n = e.u32(list); n != 0 && k < 60; n = e.u32(n + 4), k++) {
			long o = e.u32(n);
			if (o == 0) {
				println("p " + label + " " + path + "." + k + " null");
				continue;
			}
			person(label, path + "." + k, o);
			int kind = e.read(o + 0xa, 1)[0] & 0xff;
			if (kind == 0x1c || kind == 0x1f) {
				walk(label, path + "." + k + ".114", o + 0x114);
			}
			if (kind == 0x1f) {
				walk(label, path + "." + k + ".1a0", o + 0x1a0);
				walk(label, path + "." + k + ".1c0", o + 0x1c0);
			}
		}
	}

	// an order queue (head +4, orders linked by +0x68): "type/flags/id/target;" each (target = game id of +0x1C, run 26 D)
	String queue(long q) throws Exception {
		StringBuilder sb = new StringBuilder();
		for (long o = e.u32(q + 4), k = 0; o != 0 && k < 30; o = e.u32(o + 0x68), k++) {
			long tg = e.u32(o + 0x1c);
			sb.append(Integer.toHexString(e.read(o + 0x10, 1)[0] & 0xff) + "/" + Long.toHexString(e.u32(o + 0xc) & 0xffff) + "/" + (short) e.u32(o + 4)
				+ "/" + (tg == 0 ? "-" : Long.toHexString(e.u32(tg + 0x40))) + ";");
		}
		return sb.toString();
	}

	void marker(String label, long m) throws Exception {
		if (m == 0) {
			println("mk " + label + " null");
			return;
		}
		long l = e.u32(m + 0x68);
		StringBuilder ml = new StringBuilder();
		for (long n = e.u32(m + 0x28), k = 0; n != 0 && k < 40; n = e.u32(n + 4), k++) {
			long o = e.u32(n);
			ml.append(o == 0 ? "0" : Long.toHexString(e.u32(o + 0x40)) + ":" + Integer.toHexString(e.read(o + 0xa, 1)[0] & 0xff)).append(",");
		}
		println("mk " + label + " done=" + e.u32(m + 0x1c) + " n=" + e.u32(m + 0x34) + " l=" + (l == 0 ? "-" : Long.toHexString(e.u32(l + 0x40)))
			+ " f8c=" + (int) e.u32(m + 0x8c) + " car=" + (e.u32(m + 0x90) == 0 ? "-" : "car") + " mp=" + ml + " q6c=" + queue(m + 0x6c) + " q7c=" + queue(m + 0x7c));
	}

	// one person and, for an officer (0x12 / 0x14), his squad +0x98 (run 28 A)
	void who(String label, long p) throws Exception {
		if (p == 0) {
			println("p " + label + " w null");
			return;
		}
		person(label, "w", p);
		int kind = e.read(p + 0xa, 1)[0] & 0xff;
		if (kind == 0x12 || kind == 0x14) {
			int k = 0;
			// the squad list: detective +0x98, FBI leader +0x94 (0x583DC0 iterates param_1[0x25]; run 30 E)
			for (long n = e.u32(p + (kind == 0x14 ? 0x94 : 0x98)); n != 0 && k < 20; n = e.u32(n + 4), k++) {
				long o = e.u32(n);
				if (o != 0) {
					person(label, "w.98." + k, o);
				}
			}
		}
	}

	/** As EmuSteps.writeTrigTables (Trig_tables_init 0x6AF560 is stubbed). */
	void writeTrigTables() throws Exception {
		final double PI = 3.1415926536;
		ByteBuffer rows = ByteBuffer.allocate(8 * 321 * 4).order(ByteOrder.LITTLE_ENDIAN);
		int n = 2;
		for (int r = 0; r < 8; r++) {
			int count = (n >> 2) + n;
			double half = n >> 1;
			for (int i = 0; i < count; i++) {
				rows.putInt((r * 321 + i) * 4, roundAway(Math.sin(i * PI / half) * 65536.0));
			}
			rows.putInt((r * 321 + 320) * 4, roundAway(Math.tan(PI / n) * 131072.0));
			n *= 2;
		}
		e.write(0x8fce80, rows.array());
		ByteBuffer cos = ByteBuffer.allocate(33 * 4).order(ByteOrder.LITTLE_ENDIAN);
		ByteBuffer tan = ByteBuffer.allocate(33 * 4).order(ByteOrder.LITTLE_ENDIAN);
		for (int j = 0; j < 33; j++) {
			double a = j * PI * 0.0078125;
			cos.putInt(j * 4, (int) (Math.cos(a) * 65536.0));
			tan.putInt(j * 4, (int) (Math.tan(a) * 65536.0));
		}
		e.write(0x8fcdf8, cos.array());
		e.write(0x8fce7c, le(0x8ff19c, 4));
		e.write(0x8fcd70, tan.array());
	}

	static int roundAway(double x) {
		return (int) (x < 0 ? x - 0.5 : x + 0.5);
	}

	// run 34 C: "plans <label> <gang expr>" after the call: for every lieutenant of the gang's lists +0xFC and +0x11C one
	// line "plans <label> <list>.<k> gid=<id> a=<plans +0x200> b=<week copies +0x258>", each plan "type/men/flags/target"
	// (type +0x10, manpower +0x11, flag word +0xC, game id of +0x1C or -)
	// run 34 U: "plansx" adds "@<+4>,<+6>" (the order serials of the plan head) after each plan id
	void plans(String label, long gang, boolean serials) throws Exception {
		for (long off : new long[] { 0xfc, 0x11c }) {
			int k = 0;
			for (long n = e.u32(gang + off); n != 0 && k < 60; n = e.u32(n + 4), k++) {
				long o = e.u32(n);
				if (o == 0) {
					continue;
				}
				// run 34 J: "at=" the walk start +0x250 (x, y, sub x, sub y), "n114=" / "n1a0=" / "n1c0=" the counts of his group
				// +0x114, squad +0x1A0 and gangsters +0x1C0 (list count +0xC)
				StringBuilder sb = new StringBuilder("plans " + label + " " + Long.toHexString(off) + "." + k + " gid=" + Long.toHexString(e.u32(o + 0x40))
					+ " at=" + (short) e.u32(o + 0x250) + "," + (short) e.u32(o + 0x252) + "," + (e.read(o + 0x254, 1)[0] & 0xff) + "," + (e.read(o + 0x255, 1)[0] & 0xff)
					+ " n114=" + e.u32(o + 0x120) + " n1a0=" + e.u32(o + 0x1ac) + " n1c0=" + e.u32(o + 0x1cc));
				for (long lo : new long[] { 0x200, 0x258 }) {
					sb.append(lo == 0x200 ? " a=" : " b=");
					int j = 0;
					for (long m = e.u32(o + lo); m != 0 && j < 200; m = e.u32(m + 4), j++) {
						long pl = e.u32(m);
						if (pl == 0) {
							sb.append("0;");
							continue;
						}
						long tg = e.u32(pl + 0x1c);
						// run 34 J: "#<plan id +0x68>" after the target
						sb.append(Integer.toHexString(e.read(pl + 0x10, 1)[0] & 0xff) + "/" + (e.read(pl + 0x11, 1)[0] & 0xff) + "/"
							+ Long.toHexString(e.u32(pl + 0xc) & 0xffff) + "/" + (tg == 0 ? "-" : Long.toHexString(e.u32(tg + 0x40))) + "#"
							+ Long.toHexString(e.u32(pl + 0x68)) + (serials ? "&" + Long.toHexString(pl) + "@" + Integer.toHexString((short) e.u32(pl + 4) & 0xffff) + "," + Integer.toHexString((short) e.u32(pl + 6) & 0xffff) : "") + ";");
					}
				}
				println(sb.toString());
			}
		}
	}

	void tree(String label, long gang) throws Exception {
		walk(label, "fc", gang + 0xfc);
	}
}
