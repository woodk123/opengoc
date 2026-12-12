# Original-behavior switch register

The [game switch list](../crates/game/src/fixes.rs) defines the available corrections. They are enabled by default. Use `--original-bugs` to restore all switchable original behavior or `--keep-bug ID` to restore just one. You can opt back in with `--fix-bug ID` or `--fix-bugs`. IDs are case-insensitive. See [launcher and configuration options](player/known-differences.md#original-behavior-and-optional-fixes).

The table points to implementations or related entry points. A switch can reach more than one caller. The entries describe the intended change and do not certify parity.

| ID | Area | Correction when enabled | Implementation pointer |
|---|---|---|---|
| GA1 | AI and weekly planning | Base AI diplomacy on the other gang's stance toward the AI gang. | [crates/sim/src/gang_ai.rs:243](../crates/sim/src/gang_ai.rs#L243) |
| GN1 | AI and weekly planning | Use the shortest distance when comparing territory. | [crates/sim/src/territory.rs:322](../crates/sim/src/territory.rs#L322) |
| GA2 | AI and weekly planning | Use the same skill requirement when selecting and hiring guards. | [crates/sim/src/gang_ai.rs:520](../crates/sim/src/gang_ai.rs#L520) |
| GA3 | AI and weekly planning | Exclude the AI gang itself as an attack target. | [crates/sim/src/gang_ai.rs:712](../crates/sim/src/gang_ai.rs#L712) |
| GA4 | AI and weekly planning | Select an attack strategy from the matching stance rather than falling through other strategies. | [crates/sim/src/gang_ai_goals.rs:223](../crates/sim/src/gang_ai_goals.rs#L223) |
| GA5 | AI and weekly planning | Avoid dividing by zero when a robbery has no candidates. | [crates/sim/src/gang_ai_goals.rs:278](../crates/sim/src/gang_ai_goals.rs#L278) |
| GA6 | AI and weekly planning | Correct AI weapon buying and assignment. | [crates/sim/src/gang_ai_goals.rs:395](../crates/sim/src/gang_ai_goals.rs#L395) |
| GA7 | AI and weekly planning | Evaluate the AI's money need using full amounts rather than low bytes. | [crates/sim/src/gang_ai_goals.rs:479](../crates/sim/src/gang_ai_goals.rs#L479) |
| GA9 | AI and weekly planning | Keep the AI's juror choice within the valid jury. | [crates/sim/src/gang_ai_turn.rs:1111](../crates/sim/src/gang_ai_turn.rs#L1111) |
| GA10 | AI and weekly planning | Shift tile territory bits before using them as manpower. | [crates/sim/src/gang_ai_goals.rs:323](../crates/sim/src/gang_ai_goals.rs#L323) |
| GA12 | AI and weekly planning | Include the first order's bonus and reset manpower for unrelated order types. | [crates/sim/src/gang_ai_plan.rs:65](../crates/sim/src/gang_ai_plan.rs#L65) |
| GA14 | AI and weekly planning | Keep a goal type marked present while another goal of that type remains. | [crates/sim/src/gang_ai_tree.rs:113](../crates/sim/src/gang_ai_tree.rs#L113) |
| GA15 | AI and weekly planning | Assign the best weapons to the most exposed members first. | [crates/sim/src/gang_ai_arm.rs:13](../crates/sim/src/gang_ai_arm.rs#L13) |
| GA16 | AI and weekly planning | Search business candidates at their actual map positions. | [crates/sim/src/gang_ai_handlers7.rs:126](../crates/sim/src/gang_ai_handlers7.rs#L126) |
| GA17 | AI and weekly planning | Include the outermost row and column in nearby-block scans. | [crates/sim/src/gang_ai_handlers6.rs:544](../crates/sim/src/gang_ai_handlers6.rs#L544) |
| GA19 | AI and weekly planning | Test each possible hideaway or headquarters tile's visibility. | [crates/sim/src/gang_ai_handlers9.rs:1032](../crates/sim/src/gang_ai_handlers9.rs#L1032) |
| GA21 | AI and weekly planning | Avoid adding a duplicate protection goal each turn. | [crates/sim/src/gang_ai_handlers9.rs:791](../crates/sim/src/gang_ai_handlers9.rs#L791) |
| GA22 | AI and weekly planning | Start information searches around the mean known block. | [crates/sim/src/gang_ai_handlers7.rs:416](../crates/sim/src/gang_ai_handlers7.rs#L416) |
| GA23 | AI and weekly planning | Include the first map column when spreading patrol orders. | [crates/sim/src/gang_ai_patrol.rs:20](../crates/sim/src/gang_ai_patrol.rs#L20) |
| GA26 | AI and weekly planning | Use the map's actual height when exploring blocks. | [crates/sim/src/gang_ai_turn.rs:1069](../crates/sim/src/gang_ai_turn.rs#L1069) |
| GA27 | AI and weekly planning | Check for a leader before starting a whole-week plan. | [crates/sim/src/order_run.rs:943](../crates/sim/src/order_run.rs#L943) |
| GO3 | AI and weekly planning | Perform the intended retry for an area order. | [crates/sim/src/gang_ai_turn.rs:1668](../crates/sim/src/gang_ai_turn.rs#L1668) |
| K7 | AI and business accounting | Use the correct business record for type-specific extra-cost and share calculations (0x55F540). | [crates/sim/src/week.rs:2140](../crates/sim/src/week.rs#L2140) |
| GA11 | AI and weekly planning | When the AI bribes a prosecutor, price it as the prosecutor's bribe, not the judge's. | [crates/sim/src/gang_ai_turn.rs:1725](../crates/sim/src/gang_ai_turn.rs#L1725) |
| GA13 | AI and weekly planning | Do not skip the next step of an AI gang's plan when the step before it finishes. | [crates/sim/src/gang_ai_tree.rs:147](../crates/sim/src/gang_ai_tree.rs#L147) |
| GW6 | AI and weekly planning | Give every squad member their weekly pay and loyalty check even when one ahead of them deserts. | [crates/sim/src/takings/lt_week.rs:42](../crates/sim/src/takings/lt_week.rs#L42) |
| GX1 | AI and weekly planning | Give a breakaway gang all the remaining vehicles it inherits, not just one. | [crates/sim/src/succession.rs:581](../crates/sim/src/succession.rs#L581) |
| G8 | AI and business accounting | Do not carry a previously skimmed amount into a later takings calculation. | [crates/sim/src/takings.rs:67](../crates/sim/src/takings.rs#L67) |
| OD1 | AI and business accounting | Credit the gang with the takings actually transferred from a completed order. | [crates/sim/src/tick/order_steps2.rs:9](../crates/sim/src/tick/order_steps2.rs#L9) |
| GS1 | People and street behavior | Correct the scan-goal timing test. | [crates/sim/src/tick/goals.rs:1899](../crates/sim/src/tick/goals.rs#L1899) |
| GT1 | People and street behavior | Update the affected gang hoods in the life-state check. | [crates/sim/src/tick/people.rs:3104](../crates/sim/src/tick/people.rs#L3104) |
| GT2 | Street clock | Finish the week across a 32-bit clock rollover. The original skips the deadline check at 0x664D03 when the current time is below the start. | [Clock](../crates/sim/src/tick/mod.rs) and [tick options](../crates/sim/src/tick/run.rs) |
| GB2 | People and street behavior | Stop adding seen people when the four-entry list is full. | [crates/sim/src/behaviour.rs:512](../crates/sim/src/behaviour.rs#L512) |
| GB3 | People and street behavior | Decrement sightings for the hood's gang, not gang 0. | [crates/sim/src/patrol/officer.rs:458](../crates/sim/src/patrol/officer.rs#L458) |
| GO5 | People and street behavior | Look up the witness, so an intimidation order can affect the crime event. | [crates/sim/src/tick/order_business.rs:1174](../crates/sim/src/tick/order_business.rs#L1174) |
| GM3 | People and street behavior | Use the target's row sub-coordinate for line-of-sight checks. | [crates/sim/src/tick/goals.rs:1687](../crates/sim/src/tick/goals.rs#L1687) |
| GY1 | People and street behavior | Do not assign another scene to a busy member when the member search ends. | [crates/sim/src/tick/groups.rs:295](../crates/sim/src/tick/groups.rs#L295) |
| GC1 | People and street behavior | Let a blast or fire reach people on the neighbouring tiles, once each, not only those on the impact tile. | [crates/sim/src/tick/projectile.rs:277](../crates/sim/src/tick/projectile.rs#L277) |
| GB4 | People and street behavior | Do not count the same person again every time a gangster who already knows them sees them. | [crates/sim/src/tick/hood_goals.rs:197](../crates/sim/src/tick/hood_goals.rs#L197) |
| GB7 | People and street behavior | A gangster who spots another gang judges that gang, not himself. | [crates/sim/src/tick/messages.rs:755](../crates/sim/src/tick/messages.rs#L755) |
| GB8 | People and street behavior | A gangster whose companion dies responds to the officer who is there, not to the dead companion. | [crates/sim/src/tick/messages.rs:729](../crates/sim/src/tick/messages.rs#L729) |
| GK1 | People and street behavior | Let wandering people walk to their fourth stop instead of replacing it with a random place. | [crates/sim/src/tick/groups.rs:181](../crates/sim/src/tick/groups.rs#L181) |
| GQ10 | People and street behavior | Do not skip the rest of a squad for a moment after a shot or an attack. | [crates/sim/src/tick/hood_goals.rs:2070](../crates/sim/src/tick/hood_goals.rs#L2070) |
| GQ4 | People and street behavior | Make a squad join and leave an arrest or body marker together with its leader. | [crates/sim/src/tick/arrest_marker.rs:474](../crates/sim/src/tick/arrest_marker.rs#L474) |
| GM2 | People and street behavior | Report no route when the starting building has no usable door. | [crates/sim/src/path.rs:978](../crates/sim/src/path.rs#L978) |
| GP1 | Police and investigation | Correct the witness-withdrawal test used by detectives. | [crates/sim/src/crime_events.rs:479](../crates/sim/src/crime_events.rs#L479) |
| GP2 | Police and investigation | Check the next witness after removing one from the list. | [crates/sim/src/crime_events.rs:481](../crates/sim/src/crime_events.rs#L481) |
| GP4 | Police and investigation | Allow police to select a lone plain hood as a target. | [crates/sim/src/tick/hood_goals.rs:2070](../crates/sim/src/tick/hood_goals.rs#L2070) |
| GP5 | Police and investigation | Preserve patrols already assigned when allocating patrols to a multi-gang area. | [crates/sim/src/patrol/alloc.rs:339](../crates/sim/src/patrol/alloc.rs#L339) |
| GP6 | Police and investigation | Transfer a dead FBI leader's car only once. | [crates/sim/src/tick/officer_die.rs:24](../crates/sim/src/tick/officer_die.rs#L24) |
| GP7 | Police and investigation | Continue the detective weekly walk after a dissolved detective. | [crates/sim/src/crime_events.rs:483](../crates/sim/src/crime_events.rs#L483) |
| GP8 | Police and investigation | Include the listed crime categories in FBI investigations. | [crates/sim/src/crime_events.rs:440](../crates/sim/src/crime_events.rs#L440) |
| GZ1 | Police and investigation | Remove a killed prisoner from the gang. | [crates/sim/src/captive_week.rs:215](../crates/sim/src/captive_week.rs#L215) |
| GX7 | Police and investigation | Keep an arrest team aboard its truck until it reaches its stop. | [crates/sim/src/car_riders.rs:85](../crates/sim/src/car_riders.rs#L85) |
| GL1 | Courts and elections | Release the accused when a trial has no verdict. | [crates/sim/src/trial.rs:308](../crates/sim/src/trial.rs#L308) |
| GL2 | Courts and elections | Visit every perpetrator when removing a court case. | [crates/sim/src/court_week.rs:113](../crates/sim/src/court_week.rs#L113) |
| GL3 | Courts and elections | Jail the convicted lieutenant or gangster, not a retired copy. | [crates/sim/src/court_week.rs:383](../crates/sim/src/court_week.rs#L383) |
| GL4 | Courts and elections | Keep the elected judge's candidate slot associated with the new mayor. | [crates/sim/src/election_week.rs:337](../crates/sim/src/election_week.rs#L337) |
| GL5 | Courts and elections | Correct the response used for accepted and refused lawyer bribes. | [crates/sim/src/tick/lawyer_orders.rs:694](../crates/sim/src/tick/lawyer_orders.rs#L694) |
| GL6 | Courts and elections | Clear an official's payroll status when the lawyer drops the official. | [crates/sim/src/gang_week_update.rs:556](../crates/sim/src/gang_week_update.rs#L556) |
| GE1 | Territory, buildings and saves | Limit the newspaper-office filter to the nearby columns. | [crates/sim/src/news.rs:655](../crates/sim/src/news.rs#L655) |
| GX4 | Territory, buildings and saves | Check the dock group's actual block when testing existing coverage. | [crates/sim/src/building_construct.rs:1008](../crates/sim/src/building_construct.rs#L1008) |
| GX5 | Territory, buildings and saves | Give each inner building tile its own map position. | [crates/sim/src/building_construct.rs:60](../crates/sim/src/building_construct.rs#L60) |
| GW5 | Territory, buildings and saves | Drop deleted crime events from gang-group scene lists. | [crates/sim/src/week.rs:1916](../crates/sim/src/week.rs#L1916) |
| GX9 | Territory, buildings and saves | Put a breakaway gang in the first free gang slot. | [crates/sim/src/building_window.rs:216](../crates/sim/src/building_window.rs#L216) |
| GX10 | Territory, buildings and saves | Continue the FBI leader walk after a dissolved leader. | [crates/sim/src/police_week.rs:2288](../crates/sim/src/police_week.rs#L2288) |
| GX11 | Territory, buildings and saves | Unlink a killed person from the tile list that actually contains them. | [crates/sim/src/world/mod.rs:32](../crates/sim/src/world/mod.rs#L32) |
| GX12 | Territory, buildings and saves | Remove a demolished, unmanaged business from its owner's property list. | [crates/sim/src/building_remove.rs:36](../crates/sim/src/building_remove.rs#L36) |
| GX13 | Territory, buildings and saves | Count a lieutenant-run illegal business for the correct gang in elections. | [crates/sim/src/election_shares.rs:131](../crates/sim/src/election_shares.rs#L131) |
| GW10 | Territory, buildings and saves | Return a dropped gangster's own squad to the gang's pool. | [crates/sim/src/takings/lt_week.rs:197](../crates/sim/src/takings/lt_week.rs#L197) |
| GW12 | Territory, buildings and saves | Remove a hired hood from every other gang's candidate list. | [crates/sim/src/actions.rs:1234](../crates/sim/src/actions.rs#L1234) |
| G4 | Territory, buildings and saves | Check the right rival gangs for a loss in a free game. | [crates/sim/src/game_end.rs:163](../crates/sim/src/game_end.rs#L163) |
| G5 | Territory, buildings and saves | Correct a mistyped entry in the Hall of Fame wealth table. | [crates/sim/src/game_end.rs:252](../crates/sim/src/game_end.rs#L252) |
| G7 | Territory, buildings and saves | Work out a new gang member's fear from the fear setting instead of reusing the hostility one. | [crates/sim/src/population.rs:109](../crates/sim/src/population.rs#L109) |
| NC1 | New-city generation | Keep a refused civic-building attempt from affecting later spacing checks. | [crates/sim/src/new_city.rs:3039](../crates/sim/src/new_city.rs#L3039) |
| NC2 | New-city generation | Apply the base component of the new FBI head's fear calculation. | [crates/sim/src/new_city/steps.rs:413](../crates/sim/src/new_city/steps.rs#L413) |
| GU3 | Organiser and job cards | Make lieutenant swap mode select a target and enable the move action. | [crates/game/src/organiser.rs:242](../crates/game/src/organiser.rs#L242) |
| GU4 | Organiser and job cards | Show the prison and captive overlays on squad-hood cards. | [crates/game/src/org_rec.rs:570](../crates/game/src/org_rec.rs#L570) |
| GU5 | Organiser and job cards | Keep the first map selection made from a person-targeting job card. | [crates/game/src/organiser.rs:496](../crates/game/src/organiser.rs#L496) |
| GU9 | Organiser and job cards | Take a bomb from the correct stock when retrying an order. | [crates/sim/src/plans/world.rs:807](../crates/sim/src/plans/world.rs#L807) |
| GU10 | Organiser and job cards | Handle an empty interrogation result list without reading an entry. | [crates/game/src/organiser/reports.rs:1147](../crates/game/src/organiser/reports.rs#L1147) |
| GU12 | Organiser and job cards | Show each accountant card's own order. | [crates/game/src/organiser/reports.rs:33](../crates/game/src/organiser/reports.rs#L33) |
| GU13 | Organiser and job cards | Show the protection level stored on each order. | [crates/game/src/organiser/reports.rs:384](../crates/game/src/organiser/reports.rs#L384) |
| GU14 | Organiser and job cards | Disable buying information about the player's own gang. | [crates/game/src/organiser.rs:729](../crates/game/src/organiser.rs#L729) |
| GU15 | Organiser and job cards | Preserve the candidate list for the second hood category. | [crates/game/src/organiser/cardsel.rs:1257](../crates/game/src/organiser/cardsel.rs#L1257) |
| GU16 | Organiser and job cards | Clear the pressed appearance of the Recruit to Team control. | [crates/game/src/organiser.rs:516](../crates/game/src/organiser.rs#L516) |
| GU18 | Organiser and job cards | Allow typed search to select the first matching list item. | [crates/game/src/organiser/clipboard.rs:1310](../crates/game/src/organiser/clipboard.rs#L1310) |
| GU19 | Organiser and job cards | Keep the hood-pay editor within its supported range. | [crates/game/src/building_win.rs:685](../crates/game/src/building_win.rs#L685) |
| GU20 | Organiser and job cards | Hide inactive business-management controls for another gang's business. | [crates/game/src/building_win.rs:161](../crates/game/src/building_win.rs#L161) |
| GU22 | Organiser and job cards | Clear stale City Plan button states when returning from a map spread. | [crates/game/src/organiser/accountant.rs:466](../crates/game/src/organiser/accountant.rs#L466) |
| GU23 | Organiser and job cards | Make the Set Up Business panel's front control actionable. | [crates/game/src/organiser/bizcard.rs:1080](../crates/game/src/organiser/bizcard.rs#L1080) |
| GU24 | Organiser and job cards | Prevent dragging a squad portrait that is not drawn. | [crates/game/src/organiser.rs:355](../crates/game/src/organiser.rs#L355) |
| GU25 | Organiser and job cards | Refresh clipboard lists after the organiser opens. | [crates/game/src/organiser/accountant.rs:1372](../crates/game/src/organiser/accountant.rs#L1372) |
| GU27 | Organiser and job cards | Keep the Recruit category tab and candidate cards in sync. | [crates/game/src/organiser.rs:626](../crates/game/src/organiser.rs#L626) |
| GU28 | Organiser and job cards | Redraw the lieutenant panel to match the selected report tab. | [crates/game/src/organiser.rs:489](../crates/game/src/organiser.rs#L489) |
| GU2 | Audio and save compatibility | Use the installed sound filenames for women's organiser actions. | [crates/game/src/organiser.rs:1980](../crates/game/src/organiser.rs#L1980) |
| GZ3 | Audio and save compatibility | Omit the original-incompatible, uncounted arrest-marker people from saved files. | [crates/sim/src/world/save_out.rs:815](../crates/sim/src/world/save_out.rs#L815) |

## Behavior outside the switches

The earlier [release summary](player/known-differences.md) mentions unconditional changes. Recheck each path against the original before treating it as an intentional difference. These paths also explain why a simulation-only harness can differ from a running game.

| Path | Where to check | Scope |
|---|---|---|
| Finished game | [Session](../crates/game/src/session.rs) checks `game_over` before ticks, weekly turns and organiser processing. | A direct call to `week::run_week` bypasses the session guard. |
| Accountant tax history | [accountant_week](../crates/sim/src/gang_week_update.rs) advances the history index and clears the next entry. [The weekly close](../crates/sim/src/week.rs) writes the cut there. | Distinct from the business goods ledgers. |
| Goods ledgers | [WeekOptions](../crates/sim/src/week.rs) defaults to skipping the ledger step. [Session](../crates/game/src/session.rs) enables it. | Historical processing probes finish after gang turns. They do not cover this step. |
| Ending and scoring | [Simulation](../crates/sim/src/game_end.rs) and [game handoff](../crates/game/src/gameover.rs) | Only the specific G4 and G5 corrections above are controlled by those switches. |
| Vehicle lane repairs | [Load](../crates/game/src/session.rs) and [save](../crates/sim/src/world/save_out.rs) clear orphan counters and cap excessive counts. | Intended to handle stale port saves. Effects on unusual original files remain to be measured. |
| Unsafe original behavior | [AI planner](../crates/sim/src/gang_ai_turn.rs) and [weekly processing](../crates/sim/src/week.rs) can leave a node pending and report a partial result. | Examples include GA5 division by zero and an empty target slot. Preserving a crash is outside the simulation target. |
