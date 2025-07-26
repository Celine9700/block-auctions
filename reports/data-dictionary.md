# Data dictionary

Amounts are wei as decimal text. `missing` means a source partition is absent: it is never zero. `withheld_relay` / `withheld` names the relay left out of the calculation; `(none)` or an empty string means all relays. `slots.parquet` and `exclusions.parquet` cover the all-relays case only.

| File | One row per | Columns |
|---|---|---|
| `concentration.csv` | withheld relay and period (`ALL` = every complete day) | `usable_slots` denominator of coverage; `wins` matched slots, denominator of shares; `top1_wins`, `top3_wins`; `sum_squared_wins` (divide by `wins`²); `wins_with_recorded_value`; `recorded_value_wei` |
| `builders.csv` | withheld relay, day and builder key | `wins`, `wins_with_recorded_value`, `recorded_value_wei` |
| `slot_waterfall.csv` | withheld relay, day and slot status | `slots`; statuses add up to all calendar slots of the day |
| `row_dispositions.csv` | day and reason | `rows`; reasons add up to all delivery records read |
| `slots.parquet` | calendar slot | `status`, canonical `block_hash`, winning `builder_key`, `value_wei` (null = not recorded), `relay_count` |
| `exclusions.parquet` | distinct delivery record that is not a win's representative | `reason`, `rows` |

| Slot status | Meaning | In coverage denominator |
|---|---|---|
| `win` | one key, and at most one amount, for the canonical block | yes |
| `no_delivery_observed` | no relay record for the slot | yes |
| `delivery_hash_mismatch` | records exist, none for the canonical block | yes |
| `conflicting_builder_key`, `conflicting_value` | relays disagree about the canonical block; quarantined | yes |
| `no_canonical_row` | slot skipped or orphaned | no |
| `conflicting_canonical_rows` | canonical table disagrees with itself | no |
| `no_execution_payload_hash` | canonical block without a usable hash | no |
| `partition_missing` | a source file is absent for that day | no, the day is undefined |

Delivery records also use: `agreeing_relay` (same block, key and amount as the win), `repeated_observation` (another collector's copy), `unrecorded_value_superseded` (placeholder zero replaced by a recorded amount), `outside_partition_day`, `wrong_network`, `malformed_field`, `value_out_of_range` (2^127 wei or more).
