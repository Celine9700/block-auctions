-- Inputs created by src/hist.rs:
--   cfg(network), unrecorded(version)
--   calendar(day, first_slot, last_slot, complete)     one row per UTC day of the study
--   raw_delivery(day, slot, relay, block_hash, builder_key, value_raw, network, version)
--   raw_canonical(day, slot, block_root, block_hash)
-- Leave the raw rows alone. Each delivery gets exactly one reason in disposition.

-- 1. Read the 256-bit value in little-endian order. Reverse the low 16 bytes for HUGEINT.
--    Reject values of 2^127 or more so every accepted amount stays exact.
CREATE TABLE norm AS
WITH hexed AS (
  SELECT row_number() OVER () AS rid, *, hex(value_raw) AS h FROM raw_delivery
), swapped AS (
  SELECT *, CASE WHEN length(h) = 64 THEN
    array_to_string(list_transform(range(16, 0, -1), lambda i: h[2*i-1 : 2*i]), '') END AS be
  FROM hexed
), checked AS (
  SELECT s.*, version IN (SELECT version FROM unrecorded) AS is_unrecorded,
    CASE
      WHEN s.network IS DISTINCT FROM (SELECT network FROM cfg) THEN 'wrong_network'
      WHEN slot IS NULL OR relay IS NULL OR relay = '' OR version IS NULL OR be IS NULL
        OR NOT coalesce(regexp_full_match(block_hash, '0x[0-9a-f]{64}'), false)
        OR NOT coalesce(regexp_full_match(builder_key, '0x[0-9a-f]{96}'), false) THEN 'malformed_field'
      WHEN slot < c.first_slot OR slot > c.last_slot THEN 'outside_partition_day'
      WHEN h[33:64] <> repeat('0', 32) OR be[1:1] >= '8' THEN 'value_out_of_range'
    END AS bad
  FROM swapped s JOIN calendar c USING (day)
)
SELECT rid, day, slot, relay, block_hash, builder_key, is_unrecorded, bad,
  CASE WHEN bad IS NULL THEN
    ('0x' || be[1:16])::UBIGINT::HUGEINT * 18446744073709551616::HUGEINT + ('0x' || be[17:32])::UBIGINT::HUGEINT
  END AS decoded,
  CASE WHEN NOT is_unrecorded THEN decoded END AS value_wei
FROM checked;

-- 2. Keep one row per observation. When collectors agree on the slot, relay, hash and key,
--    prefer a recorded amount over a placeholder zero.
CREATE TABLE ranked AS
SELECT *,
  count(value_wei) OVER (PARTITION BY day, slot, relay, block_hash, builder_key) AS recorded_siblings,
  row_number() OVER (PARTITION BY day, slot, relay, block_hash, builder_key, value_wei ORDER BY rid) AS copy_no
FROM norm WHERE bad IS NULL;

CREATE TABLE obs AS
SELECT rid, day, slot, relay, block_hash, builder_key, value_wei FROM ranked
WHERE copy_no = 1 AND (value_wei IS NOT NULL OR recorded_siblings = 0);

-- 3. Determine each slot's status from the canonical table alone.
CREATE TABLE slot_state AS
WITH canon AS (
  SELECT day, slot, count(DISTINCT (block_root, coalesce(block_hash, ''))) AS versions,
         max(nullif(nullif(block_hash, ''), '0x' || repeat('0', 64))) AS block_hash
  FROM raw_canonical GROUP BY day, slot
), all_slots AS (
  SELECT day, complete, unnest(range(first_slot, last_slot + 1)) AS slot FROM calendar
)
SELECT a.day, a.slot, c.block_hash,
  CASE WHEN NOT a.complete THEN 'partition_missing'
       WHEN c.slot IS NULL THEN 'no_canonical_row'
       WHEN c.versions > 1 THEN 'conflicting_canonical_rows'
       WHEN c.block_hash IS NULL THEN 'no_execution_payload_hash'
       ELSE 'usable' END AS state
FROM all_slots a LEFT JOIN canon c ON c.day = a.day AND c.slot = a.slot;

-- 4. Decide each usable slot with all relays ('') and then with one relay left out at a time.
CREATE TABLE scenario AS
SELECT '' AS withheld UNION ALL
SELECT DISTINCT relay FROM obs JOIN calendar USING (day) WHERE complete;

CREATE TABLE slot_result AS
WITH d AS (
  SELECT s.withheld, o.day, o.slot,
    count(*) FILTER (o.block_hash = st.block_hash) AS matched,
    count(DISTINCT o.relay) FILTER (o.block_hash = st.block_hash) AS relay_count,
    count(DISTINCT o.builder_key) FILTER (o.block_hash = st.block_hash) AS keys,
    count(DISTINCT o.value_wei) FILTER (o.block_hash = st.block_hash) AS amounts,
    min(o.builder_key) FILTER (o.block_hash = st.block_hash) AS builder_key,
    max(o.value_wei) FILTER (o.block_hash = st.block_hash) AS value_wei
  FROM scenario s JOIN obs o ON o.relay <> s.withheld
  JOIN slot_state st ON st.day = o.day AND st.slot = o.slot AND st.state = 'usable'
  GROUP BY ALL
), decided AS (
  SELECT s.withheld, st.day, st.slot, st.block_hash, d.relay_count, d.builder_key, d.value_wei,
    CASE WHEN st.state <> 'usable' THEN st.state
         WHEN d.slot IS NULL THEN 'no_delivery_observed'
         WHEN d.matched = 0 THEN 'delivery_hash_mismatch'
         WHEN d.keys > 1 THEN 'conflicting_builder_key'
         WHEN d.amounts > 1 THEN 'conflicting_value'
         ELSE 'win' END AS status
  FROM scenario s CROSS JOIN slot_state st
  LEFT JOIN d ON d.withheld = s.withheld AND d.day = st.day AND d.slot = st.slot
)
SELECT withheld, day, slot, block_hash, status,
  CASE WHEN status = 'win' THEN builder_key END AS builder_key,
  CASE WHEN status = 'win' THEN value_wei END AS value_wei,
  CASE WHEN status = 'win' THEN relay_count ELSE 0 END AS relay_count
FROM decided;

-- 5. With all relays included, give each delivery one reason, even if several relays saw the same win.
CREATE TABLE disposition AS
WITH kept AS (
  SELECT o.rid,
    CASE WHEN st.state <> 'usable' THEN st.state
         WHEN o.block_hash <> st.block_hash THEN 'delivery_hash_mismatch'
         WHEN r.status <> 'win' THEN r.status
         WHEN row_number() OVER (PARTITION BY o.day, o.slot, o.block_hash ORDER BY o.relay, o.rid) = 1 THEN 'win'
         ELSE 'agreeing_relay' END AS reason
  FROM obs o
  JOIN slot_state st ON st.day = o.day AND st.slot = o.slot
  JOIN slot_result r ON r.withheld = '' AND r.day = o.day AND r.slot = o.slot
)
SELECT n.rid, n.day, n.slot, n.relay, n.block_hash, n.builder_key,
  coalesce(n.bad, k.reason,
    CASE WHEN n.value_wei IS NULL AND x.recorded_siblings > 0 THEN 'unrecorded_value_superseded'
         ELSE 'repeated_observation' END) AS reason
FROM norm n LEFT JOIN kept k USING (rid) LEFT JOIN ranked x USING (rid);

-- 6. Total the wins by builder and measure concentration by day and across the full period.
CREATE TABLE builder_day AS
SELECT withheld, day, builder_key, count(*) AS wins, count(value_wei) AS valued_wins,
       coalesce(sum(value_wei), 0)::HUGEINT AS value_wei
FROM slot_result WHERE status = 'win' GROUP BY ALL;

CREATE TABLE concentration AS
WITH per_key AS (
  SELECT withheld, day AS period, builder_key, wins, valued_wins, value_wei FROM builder_day
  UNION ALL
  SELECT withheld, 'ALL', builder_key, sum(wins), sum(valued_wins), sum(value_wei) FROM builder_day GROUP BY ALL
), ordered AS (
  SELECT *, row_number() OVER (PARTITION BY withheld, period ORDER BY wins DESC, builder_key) AS place FROM per_key
), usable AS (
  SELECT withheld, coalesce(day, 'ALL') AS period,
    count(*) FILTER (status NOT IN ('no_canonical_row', 'conflicting_canonical_rows', 'no_execution_payload_hash')) AS usable
  FROM slot_result WHERE status <> 'partition_missing' GROUP BY withheld, ROLLUP (day)
)
SELECT u.withheld, u.period, u.usable::BIGINT AS usable,
  coalesce(sum(wins), 0)::BIGINT AS wins,
  coalesce(sum(wins) FILTER (place = 1), 0)::BIGINT AS top1,
  coalesce(sum(wins) FILTER (place <= 3), 0)::BIGINT AS top3,
  coalesce(sum(wins * wins), 0)::HUGEINT AS sum_squares,
  coalesce(sum(valued_wins), 0)::BIGINT AS valued_wins,
  coalesce(sum(value_wei), 0)::HUGEINT AS value_wei
FROM usable u LEFT JOIN ordered o USING (withheld, period) GROUP BY ALL;

-- 7. Count the slots where different builder keys claim the same canonical block.
CREATE TABLE key_pair AS
SELECT a.builder_key AS key_a, b.builder_key AS key_b, count(DISTINCT (a.day, a.slot)) AS slots
FROM obs a JOIN obs b ON a.day = b.day AND a.slot = b.slot AND a.block_hash = b.block_hash AND a.builder_key < b.builder_key
JOIN slot_state st ON st.day = a.day AND st.slot = a.slot AND st.state = 'usable' AND st.block_hash = a.block_hash
GROUP BY ALL;
