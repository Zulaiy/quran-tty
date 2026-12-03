# quran-tty: the usual tasks, by name. `make` lists them.
#
# Everything here is a thin wrapper around cargo and the scripts in this
# repository; nothing needs make to work.

CARGO  ?= cargo
PYTHON ?= python3
# Passed to qtty by `make run`, e.g. `make run ARGS=2:255`.
ARGS   ?=
# Passed to install.sh by `make install`, e.g. `make install INSTALL=--all`.
INSTALL ?=

DB := data/quran-tty.db

.PHONY: help build release run doctor data fonts recite setup \
        test lint check install uninstall purge clean

help: ## list these tasks
	@echo "quran-tty: make <task>"
	@echo
	@awk -F ':.*## ' '/^[a-z][a-z-]*:.*## / { printf "  %-10s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)
	@echo
	@echo "First time in a checkout:  make setup && make run"

# -- build and run ------------------------------------------------------------

build: ## build qtty for development (target/debug/qtty)
	$(CARGO) build -p quran-tty --locked

release: ## build an optimised qtty (target/release/qtty)
	$(CARGO) build --release -p quran-tty --locked

run: ## run qtty from this checkout (make run ARGS=2:255)
	$(CARGO) run --release -p quran-tty --locked -- $(ARGS)

doctor: ## report what qtty finds: terminal, data, fonts, audio
	$(CARGO) run --release -p quran-tty --locked -- doctor

# -- data ---------------------------------------------------------------------

# The database is built from quran.com and others (about 3 minutes); it is
# not in git. Built once: delete the file to build it again.
$(DB):
	$(PYTHON) -I scripts/fetch_extras.py
	$(PYTHON) -I scripts/build_db.py all

data: $(DB) ## build the Quran database into data/ (once, about 3 minutes)

fonts: data ## fetch and check the mushaf page fonts
	$(CARGO) run --release -p quran-tty --locked -- setup

recite: ## install what follows your own recitation (needs Node.js)
	$(CARGO) run --release -p quran-tty --locked -- setup recite

setup: fonts ## everything needed to read from this checkout: database and fonts

# -- checks -------------------------------------------------------------------

test: ## run the tests
	$(CARGO) test --workspace --locked

lint: ## run clippy, warnings as errors
	$(CARGO) clippy --workspace --all-targets --locked -- -D warnings

check: test lint ## tests and clippy, as CI runs them

# -- install ------------------------------------------------------------------

# Through install.sh, so the command and its data end up where an installed
# qtty looks for them (not only in this checkout).
install: ## install qtty, its data and missing tools (INSTALL=--all adds audio and recite)
	QTTY_SRC="$(CURDIR)" sh install.sh $(INSTALL)

uninstall: ## remove the installed qtty command (keeps data)
	sh install.sh --uninstall

purge: ## remove the installed command, its data and your saved state
	sh install.sh --uninstall --purge

clean: ## remove build output (keeps data/)
	$(CARGO) clean
