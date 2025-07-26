SHELL := /bin/bash
RUN = nice cargo run -q --locked -j6 --

.PHONY: setup fetch report sim note study test test-real demo fixture
setup:            ## compile everything
	nice cargo build --locked -j6 --all-targets
fetch:            ## download or verify the locked partitions (~25 MB)
	$(RUN) fetch
report:           ## historical analysis: JSON, CSV, Parquet, dashboard data
	$(RUN) report --dashboard dashboard/data/real.js
	$(RUN) report --first-day 2025-03-10 --last-day 2025-03-12 --manifest tests/fixtures/slice/manifest.json --raw tests/fixtures/slice \
	  --out reports/fixture --dashboard dashboard/data/slice.js --name slice --label fixture
sim:              ## synthetic comparison
	$(RUN) sim --dashboard dashboard/data/simulation.js
note:             ## reports/research-note.md from the two JSON files
	$(RUN) note
study: fetch report sim note
test:             ## offline; the frozen real day runs too when data/raw is present
	node --test Auction-study/model.test.js dashboard/logic.test.js
	nice cargo test --locked -j6
test-real:        ## fail if the frozen real day cannot be reproduced
	AUCTIONS_REQUIRE_REAL=1 nice cargo test --locked -j6 --test real_day -- --nocapture
demo:             ## offline: fixture report, simulation, then open the page
	$(MAKE) --no-print-directory sim
	$(RUN) report --first-day 2025-03-10 --last-day 2025-03-12 --manifest tests/fixtures/slice/manifest.json --raw tests/fixtures/slice \
	  --out reports/fixture --dashboard dashboard/data/slice.js --name slice --label fixture
	@echo "Open dashboard/index.html in a browser (no server needed)."
fixture:          ## rebuild tests/fixtures/slice from the locked real files
	nice cargo run -q --locked -j6 --example make_slice
