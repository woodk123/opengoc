# Known differences and accuracy

OpenGOC is an independent reimplementation, not a promise of complete parity. Its behavior depends on the build, game-data installation, selected display options and enabled mods. This page summarizes measured limits and intentional compatibility choices; it contains no original dialogue or game-data tables. The exactness scoreboard documents the measurements and their limits. The project also keeps a separate technical issue register for maintainers.

## Latest changes (0.2.9)

- Fixed in 0.2.9: the map editor writing into the install folder, a crash from very short repeating sounds, and unclear start-up messages. Scenario 4 now matches the original for 49 weeks and Scenario 3 for 35.
- The original itself crashes or hangs in some very long games; those cannot be compared further.

## Changes in 0.2.8

- Fixed in 0.2.8: saves that could not be loaded after a conviction, a crash in the Objectives window, and a drift in two scenarios that 0.2.7 introduced.
- All order types and organiser actions and the generation of new cities have been compared with the original. Some games, especially multiplayer starts and random cities, still differ in later weeks.
- A native Linux build, first released in 0.2.6.
- Fixed in 0.2.6: organiser pop-up boxes could not be clicked at the 640-wide view, and the loading screen's noises carried on into the game.
- Closer to the original in continuous play, in 0.2.7: the tested starting games match for at least 12 weeks played straight through (minor bookkeeping fields aside), most for 15 or more.
- Weeks with player orders are now compared with the original; the tested order types match apart from a few rare cases.

## Changes in 0.2.3

- Long games: the tested single-player campaigns were compared with the original week by week through week 56 with no differences at the checkpoints, and weekly processing now clears the same flags, tags and pending messages the original clears.
- Endings and the Hall of Fame: every tested ending matched the original - 30 cases covering natural and constructed wins and losses for every ending, plus free games forced far beyond their usual length. The ending, the page returned to, the final rank, the complete save and the Hall of Fame file all matched, byte for byte for the file.
- Corrections now included (each behind a switch): the free game's loss check, the mistyped Hall of Fame table entry, a new member's fear value, a paid gangster's carried-over skim, firebombs and burning projectiles around the impact, a walker's fourth waypoint, a route starting at a building without a usable door, a squad joining an arrest marker, a shot inside a squad turn, the weekly walk after a deserter, a breakaway gang's vehicles, a gangster answering the right opponent, repeated sighting-list entries, and the computer gangs' goal walk and bribe price. The endings fixes, the finished-game stop and the accountant's tax history are unconditional.
- Not verified yet: campaigns much longer than the tested weeks, starts and rare situations outside the tested set (unusual organiser combinations, unusual fights between several gangs, hand-edited saves), every computer-gang decision, every display state and every audio path.

The switch table below says which correction is behind which switch name.

## Original behavior and optional fixes

Every implemented bug-fix switch is enabled by default. Use `--original-bugs` (or check **Use original behavior** in the launcher) to restore original behavior for all switches; `--keep-bug ID` restores original behavior for one issue while leaving the other fixes enabled. The launcher checkbox is off by default. The older `--keep-bugs` and `keep_bugs = true` setting remain accepted as aliases.

`--fix-bug ID` (repeatable or comma-separated) and `--fix-bugs` remain available to explicitly enable individual or all fixes, including in original-behavior mode. `original_bugs = true` in `opengoc.toml` selects original behavior; `fix_bugs` continues to accept a list or `"all"`. These switches cover only the entries below; they do not resolve every issue in the technical register. Some fixes change simulation outcomes; others affect only presentation, saving, or new-city generation. They are not a guarantee that every reported issue is fixed.

| Area | ID | What the fix changes |
|---|---|---|
| AI and weekly planning | `GA1` | Base AI diplomacy on the other gang's stance toward the AI gang. |
| AI and weekly planning | `GN1` | Use the shortest distance when comparing territory. |
| AI and weekly planning | `GA2` | Use the same skill requirement when selecting and hiring guards. |
| AI and weekly planning | `GA3` | Exclude the AI gang itself as an attack target. |
| AI and weekly planning | `GA4` | Select an attack strategy from the matching stance rather than falling through other strategies. |
| AI and weekly planning | `GA5` | Avoid dividing by zero when a robbery has no candidates. |
| AI and weekly planning | `GA6` | Correct AI weapon buying and assignment. |
| AI and weekly planning | `GA7` | Evaluate the AI's money need using full amounts rather than low bytes. |
| AI and weekly planning | `GA9` | Keep the AI's juror choice within the valid jury. |
| AI and weekly planning | `GA10` | Shift tile territory bits before using them as manpower. |
| AI and weekly planning | `GA12` | Include the first order's bonus and reset manpower for unrelated order types. |
| AI and weekly planning | `GA14` | Keep a goal type marked present while another goal of that type remains. |
| AI and weekly planning | `GA15` | Assign the best weapons to the most exposed members first. |
| AI and weekly planning | `GA16` | Search business candidates at their actual map positions. |
| AI and weekly planning | `GA17` | Include the outermost row and column in nearby-block scans. |
| AI and weekly planning | `GA19` | Test each possible hideaway or headquarters tile's visibility. |
| AI and weekly planning | `GA21` | Avoid adding a duplicate protection goal each turn. |
| AI and weekly planning | `GA22` | Start information searches around the mean known block. |
| AI and weekly planning | `GA23` | Include the first map column when spreading patrol orders. |
| AI and weekly planning | `GA26` | Use the map's actual height when exploring blocks. |
| AI and weekly planning | `GA27` | Check for a leader before starting a whole-week plan. |
| AI and weekly planning | `GO3` | Perform the intended retry for an area order. |
| AI and weekly planning | `K7` | Use the correct business record for type-specific extra-cost and share calculations (0x55F540). |
| AI and weekly planning | `GA11` | When the AI bribes a prosecutor, price it as the prosecutor's bribe, not the judge's. |
| AI and weekly planning | `GA13` | Do not skip the next step of an AI gang's plan when the step before it finishes. |
| AI and weekly planning | `GW6` | Give every squad member their weekly pay and loyalty check even when one ahead of them deserts. |
| AI and weekly planning | `GX1` | Give a breakaway gang all the remaining vehicles it inherits, not just one. |
| AI and business accounting | `G8` | Do not carry a previously skimmed amount into a later takings calculation. |
| AI and business accounting | `OD1` | Credit the gang with the takings actually transferred from a completed order. |
| People and street behavior | `GS1` | Correct the scan-goal timing test. |
| People and street behavior | `GT1` | Update the affected gang hoods in the life-state check. |
| People and street behavior | `GT2` | Let the week end if the game clock wraps past its maximum value while the streets are running. |
| People and street behavior | `GB2` | Stop adding seen people when the four-entry list is full. |
| People and street behavior | `GB3` | Decrement sightings for the hood's gang, not gang 0. |
| People and street behavior | `GO5` | Look up the witness, so an intimidation order can affect the crime event. |
| People and street behavior | `GM3` | Use the target's row sub-coordinate for line-of-sight checks. |
| People and street behavior | `GY1` | Do not assign another scene to a busy member when the member search ends. |
| People and street behavior | `GC1` | Let a blast or fire reach people on the neighbouring tiles, once each, not only those on the impact tile. |
| People and street behavior | `GB4` | Do not count the same person again every time a gangster who already knows them sees them. |
| People and street behavior | `GB7` | A gangster who spots another gang judges that gang, not himself. |
| People and street behavior | `GB8` | A gangster whose companion dies responds to the officer who is there, not to the dead companion. |
| People and street behavior | `GK1` | Let wandering people walk to their fourth stop instead of replacing it with a random place. |
| People and street behavior | `GQ10` | Do not skip the rest of a squad for a moment after a shot or an attack. |
| People and street behavior | `GQ4` | Make a squad join and leave an arrest or body marker together with its leader. |
| People and street behavior | `GM2` | Report no route when the starting building has no usable door. |
| Police and investigation | `GP1` | Correct the witness-withdrawal test used by detectives. |
| Police and investigation | `GP2` | Check the next witness after removing one from the list. |
| Police and investigation | `GP4` | Allow police to select a lone plain hood as a target. |
| Police and investigation | `GP5` | Preserve patrols already assigned when allocating patrols to a multi-gang area. |
| Police and investigation | `GP6` | Transfer a dead FBI leader's car only once. |
| Police and investigation | `GP7` | Continue the detective weekly walk after a dissolved detective. |
| Police and investigation | `GP8` | Include the listed crime categories in FBI investigations. |
| Police and investigation | `GZ1` | Remove a killed prisoner from the gang. |
| Police and investigation | `GX7` | Keep an arrest team aboard its truck until it reaches its stop. |
| Courts and elections | `GL1` | Release the accused when a trial has no verdict. |
| Courts and elections | `GL2` | Visit every perpetrator when removing a court case. |
| Courts and elections | `GL3` | Jail the convicted lieutenant or gangster, not a retired copy. |
| Courts and elections | `GL4` | Keep the elected judge's candidate slot associated with the new mayor. |
| Courts and elections | `GL5` | Correct the response used for accepted and refused lawyer bribes. |
| Courts and elections | `GL6` | Clear an official's payroll status when the lawyer drops the official. |
| Territory, buildings and saves | `GE1` | Limit the newspaper-office filter to the nearby columns. |
| Territory, buildings and saves | `GX4` | Check the dock group's actual block when testing existing coverage. |
| Territory, buildings and saves | `GX5` | Give each inner building tile its own map position. |
| Territory, buildings and saves | `GW5` | Drop deleted crime events from gang-group scene lists. |
| Territory, buildings and saves | `GX9` | Put a breakaway gang in the first free gang slot. |
| Territory, buildings and saves | `GX10` | Continue the FBI leader walk after a dissolved leader. |
| Territory, buildings and saves | `GX11` | Unlink a killed person from the tile list that actually contains them. |
| Territory, buildings and saves | `GX12` | Remove a demolished, unmanaged business from its owner's property list. |
| Territory, buildings and saves | `GX13` | Count a lieutenant-run illegal business for the correct gang in elections. |
| Territory, buildings and saves | `GW10` | Return a dropped gangster's own squad to the gang's pool. |
| Territory, buildings and saves | `GW12` | Remove a hired hood from every other gang's candidate list. |
| Territory, buildings and saves | `G4` | Check the right rival gangs for a loss in a free game. |
| Territory, buildings and saves | `G5` | Correct a mistyped entry in the Hall of Fame wealth table. |
| Territory, buildings and saves | `G7` | Work out a new gang member's fear from the fear setting instead of reusing the hostility one. |
| New-city generation | `NC1` | Keep a refused civic-building attempt from affecting later spacing checks. |
| New-city generation | `NC2` | Apply the base component of the new FBI head's fear calculation. |
| Organiser and job cards | `GU3` | Make lieutenant swap mode select a target and enable the move action. |
| Organiser and job cards | `GU4` | Show the prison and captive overlays on squad-hood cards. |
| Organiser and job cards | `GU5` | Keep the first map selection made from a person-targeting job card. |
| Organiser and job cards | `GU9` | Take a bomb from the correct stock when retrying an order. |
| Organiser and job cards | `GU10` | Handle an empty interrogation result list without reading an entry. |
| Organiser and job cards | `GU12` | Show each accountant card's own order. |
| Organiser and job cards | `GU13` | Show the protection level stored on each order. |
| Organiser and job cards | `GU14` | Disable buying information about the player's own gang. |
| Organiser and job cards | `GU15` | Preserve the candidate list for the second hood category. |
| Organiser and job cards | `GU16` | Clear the pressed appearance of the Recruit to Team control. |
| Organiser and job cards | `GU18` | Allow typed search to select the first matching list item. |
| Organiser and job cards | `GU19` | Keep the hood-pay editor within its supported range. |
| Organiser and job cards | `GU20` | Hide inactive business-management controls for another gang's business. |
| Organiser and job cards | `GU22` | Clear stale City Plan button states when returning from a map spread. |
| Organiser and job cards | `GU23` | Make the Set Up Business panel's front control actionable. |
| Organiser and job cards | `GU24` | Prevent dragging a squad portrait that is not drawn. |
| Organiser and job cards | `GU25` | Refresh clipboard lists after the organiser opens. |
| Organiser and job cards | `GU27` | Keep the Recruit category tab and candidate cards in sync. |
| Organiser and job cards | `GU28` | Redraw the lieutenant panel to match the selected report tab. |
| Audio and save compatibility | `GU2` | Use the installed sound filenames for women's organiser actions. |
| Audio and save compatibility | `GZ3` | Omit the original-incompatible, uncounted arrest-marker people from saved files. |

The switch descriptions above summarize the implemented corrections, not a claim that each one's intent has been confirmed by a full playthrough. The technical register identifies which issues are emulator-confirmed, code-read, or still uncertain. In particular, `GZ3` addresses an original save-reader incompatibility; saves made before or without that fix may not have the same cross-version behavior.

## What has and has not been measured

The exactness scoreboard's dated measurements are bounded comparisons, not an overall parity score:

- All 20 original scenario and multiplayer-scenario starts and all four tutorial starts were field-equal in the measured comparison. Five generated-city starts retained five differences in five fields.
- Week-end checkpoints were equal in all 100 measured comparisons. This isolates the week-end routine; it is not the same as a complete played week.
- Week-processing comparisons were equal in all 99 rows of the current scoreboard summary. The campaigns followed past week 32 add 36 more rows at weeks 33 to 38, all equal, so the tested single-player games were compared week by week into week 38.
- The tracked weekly comparison baseline has 853 rows: 848 compare with no differences, and 5 keep small recorded differences (one week-end row and four ticked weeks, 1 to 4 fields each). A difference is only recorded once it is understood, and no row is above its baseline.
- Tick coverage is partial. Some city and scenario checkpoints matched; a later-week save retained differences in eight fields, and the ticked weeks above are the remaining small differences.
- Endings and scoring: on 30 tested cases (natural wins at the weeks where the tested campaigns end, constructed wins and losses for every ending, and free games forced far beyond their usual length) the ending code, the page returned to, the final rank, the complete save and the byte-for-byte Hall of Fame table all matched the original.
- The measured Street, City Plan and selected UI image areas had no differing pixels in those comparisons. This does not cover every resolution, moving scene, organiser contents, or UI state.

These results do not establish full campaign parity, every AI decision, all scenarios after many weeks, every save state, or every display and audio path. Two limits matter most for players: the campaigns were followed to week 38, not to the end of every possible long game, and rare situations (unusual organiser states, unusual multi-gang fights, hand-edited save files) are reached neither by the fixed set of comparisons nor by the tests. Audio parity remains in progress; some ambient loops and spatial-pitch conditions are not fully verified. Many UI states and organiser contents remain unmeasured. See the scoreboard for definitions, dates and evidence.

## Saves and multiplayer

There is bounded positive evidence for cross-version saves: the original executable accepted several saves written by OpenGOC in its original-format layout, then completed selected week-processing comparisons. This is not a guarantee for every save or every point in a game. In particular, the `GZ3` issue concerns saves taken while arrest markers hold people; use the fix and keep backups when testing transfers. Expanded-city and additional-gang save formats are not readable by the original game. Do not rely on saves being transferable between OpenGOC builds or to the original game.

The main-menu Multiplayer entry is not available in this release. There is no implemented network lobby, host/join flow, or networked multiplayer session. The engine can load the original multiplayer-scenario data as an offline scenario input, but that is not network play. Multiplayer compatibility is therefore not established.

## Game and display options

- The game has one gameplay mode. Display options include original-size and wide/custom high-resolution layouts, with scaling and filtering choices. Resizing, filtering and scaling can change how the picture looks; some screens keep their original layout.
- Mods are optional additions, not part of a vanilla run. The built-in vanilla profile starts with mods disabled. A modded profile can change presentation or other behavior; keep separate saves or backups if you switch profiles.
- The launcher checkbox and `--original-bugs` opt back into original behavior; otherwise implemented fixes are enabled by default. See [display and audio](display-and-audio.md) and [mods](mods.md).
