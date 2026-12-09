# The Goose3 wallet's release log

`goosecoin-wallet.log` lists every release of the wallet, one signed line each, in order. Wallets install
an update only when it is in this log, and by themselves only a day after they first saw it here. Lines
are only ever added at the end: a wallet that sees a line change or go stops updating.

Check it yourself: `python3 -I node/tools/release_log.py verify goosecoin-wallet.log` from a copy of
the main repository. The format and the rules: node/docs/RELEASES.md.
