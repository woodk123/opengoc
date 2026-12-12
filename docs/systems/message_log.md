# The players' message logs (0x480360 / 0x480700 / 0x481000, 0x481C20)

Code: `sim::message_log` (state in `World::message_log`, not saved), front end `crates/game/src/msglog.rs`
(F5..F8 open list 0..3, four buttons in the status strip, `--log N --demo-msg` for `--png`).

- Four logs, one per gang (game `+0x24D4 + 4·gang`); the maker is called on the log of the *person's own gang*
  (`+0x84 & 0x1F`; skipped for 0xF = no gang). Each log has four lists: 0 Combat Messages (kinds 0..2), 1 Gangsters and
  Police (3..7), 2 Failed Orders (8), 3 Waiting/Priority (9..11); flags `+0x88 + list` (new message), `+0x90` (muted).
- Message object (0x18 bytes): `+1` kind, `+8` text, `+0xC` position (4 + 2 bytes = x, y, sub-x, sub-y), `+0x14` running
  number. Text = `From: <name>\nLocation: <place>\nMessage: <text>` (labels at 0x79B7C0 "From", "Location", "Message").
  The name is `first "nick" last` for the hood types 0x1A..0x1F (0x712D30), `first last` otherwise.
  - 0x480360 kind 0 the under-attack line at his own position; 0x480700 kind 2 the fight-on line at the other's
    position; 0x481000 kind 7 "I've just seen <name> moving round here!" (+ trailing `\n`) at the seen person's position.
- `MessageLog_add` 0x481C20: the duplicate filter 0x481E20 (same kind, kind 0 also the same text, kind 7 compares the
  fourth line after its first byte, which for a gang member contains the ink and quoted name, kind 1 and 3..6, 8.. are never filtered): an older message of the same kind within
  `Pos_distance < 1000` (sub-units, ~10 tiles) drops the new one, a farther one is replaced (the new one takes its number);
  then a list of more than 9 loses its oldest. Every accepted local message on an unmuted, unfiltered list requests a beep (0x6ABA50) and resets speed (0x74E470), even with an unread alert.
  Weekly: 0x482450 clears all four lists and their alerts (run 50 d, full decompile) and sets muted for every log but the local one.
- Callers wired (all in `sim::tick`): Gangster_answer_gang 0x4CA9D0 (kind 2), Hood_add_seen 0x6F66E0 (kind 2 and 7),
  Hood_search_tile 0x6F6EB0 (7), Gangster 0x4CA5E0 "gang spotted" (7), Hood_on_message / 0x4C9A60 (kind 0).
  `Gangster_on_message` 0x4C9A60 code 0 (someone near him, `Person_alarm_area`) posts kind 2 only when his gang is
  not 0xF, the sender's `+0xB4` is neither −1 (not shooting) nor his gang, a sender of a hood class is of another
  gang, and the line of sight holds (disassembly 0x4C9F2D..0x4C9F87). 0x6F66E0's kind 2 also needs the seen
  person's own head goal to be a shot with a target. Run 82 l: the port posted kind 2 for every code 0 (player
  report: sightings showed as the fight-on line); fixed in `tick::messages::code0_fight_report`.

## Window (type 0x15, run 32 F)
Ported in `crates/game/src/msglog.rs` (its module doc has the details): `MessageLog_open` 0x482770 at the local log's
`+0xD0/+0xD4` (ctor 0x47FF60: (screen w − 300, 0x46); drag end 0x69CBD0 → 0x482E30), one message shown with
Earliest / Previous / Next / Most Recent, View Event (the main view to the message's place), Clear (0x482D00
deletes it), the counter "%d / %d", the strip 0x52 with the list filters `+0x8C + k` (0x482B80; the message
buttons show state 2 while on) and the gang filters `+0x92 + j`; the update 0x69B4B0 clears the shown list's
new-message flag and copies the list again. The list filter gates `MessageLog_add`'s beep and clock reset (0x74E470,
a no-longer-slows-accelerated-time tooltip); the simulation applies it inside the tick before the clock advances (0x664D22). The override button 0x19C
toggles `+0xA4` and muted `+0x90` (0x482930). Ctrl+F5..F8: the newest message's place (0x482960).
Run 32 H: the gang filters `+0x92 + j` are the makers' gate in the sim (`MessageLogs::wanted`: the colour of the
person's gang, game `+0x214`, for the "seen" maker 0x481000 the seen person's; `+0x96` / `+0x97` for the police / F.B.I.
raid makers), read from `World::values.option_flags` (the local log's flags only); `MessageLog_save_flags` 0x482BC0 /
`MessageLog_load_flags` 0x482C50 keep them in chunk 9 (the dword `+0x8C` with bits 1..6 = `+0x92..+0x97`), the window
copies them both ways. The message buttons (0x482800) blink for 5 s after each message added to the local log
(`+0xAC + 4 i`, `Log::added` in the sim) on a 1-s toggle, and show lit while held (`+0xA5 + i` = 3, 0x4827E0); the
override `+0xA4` is not saved.

## TODO(verify)
- Golden test against the emulator (only structure + format strings checked; `crates/sim/tests/message_log.rs`).
- The `+0x92 + colour` gate flag, the log window art (class 0x15, MessageButtons.spr), jump-to-place (Ctrl+F5..F8),
  sound/flash. (Run 50 d: 0x482450 clears all four lists. Run 50 d4: the seen name's colour codes
  `\n\x02<gang ink>first "nick" last\n\x02\x01` (gang byte 0..3; table 0x7AF9FC) are made, `message_log::seen_name`;
  the place text 0x60C590 is ported as `message_log::place`: off the map nothing, street tiles 0x70A8A0 without its
  park cases 0x3E..0x43 (emulator gold `the recorded output`), buildings their name / "Unknown", kind 0xC "Alley".)
- 0x4386E0 (the weekly-report entry beside 0x481000) is not made (stub counter "report 0x4386E0").
- Makers 0x4808C0 kidnapped, 0x480A90 / 0x480C60 police / F.B.I. raid, 0x480E30 arrested: done (officer_die.md); DEAD! (0x480530) and the order reports 0x481290 / 0x481670 / 0x481860: done (crime_reports.md).
