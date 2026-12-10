# One goosecoin-3 fetcher (fetchers/a, b or c); fetchers/deploy/start.py picks the network (NET_ID) and,
# on goosecoin-3, takes the oracle secret from FETCHER_SECRET_HEX.
# Build from the repository root: docker build -f fetchers/deploy/Dockerfile .
FROM python:3.13-slim
RUN apt-get update && apt-get install -y --no-install-recommends gcc g++ make cmake libc6-dev git ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY node/vendor/PINS node/vendor/PINS
COPY node/crates/goose-ffi/c node/crates/goose-ffi/c
COPY chain3 chain3
# goosecoin-3's public launch keys: chain3/goose3/params.py reads them at start
COPY spec/launch-keys.json spec/launch-keys.json
# goosecoin-main's public launch keys (start.py checks FETCHER_SECRET_HEX against its oracle keys)
COPY spec/launch-keys-mainnet.json spec/launch-keys-mainnet.json
# ML-DSA-44 from the pinned mldsa-native source (chain3/native/build.sh checks the pin)
RUN PIN="$(awk '$1 == "mldsa-native" { print $2 }' node/vendor/PINS)" \
    && git clone -q https://github.com/pq-code-package/mldsa-native node/vendor/mldsa-native \
    && git -C node/vendor/mldsa-native checkout -q "$PIN" \
    && sh chain3/native/build.sh \
    && rm -rf node/vendor/mldsa-native/.git
# RandomX from the pinned source, for the proof-of-work check of every block the fetchers apply
# (chain3/goose3/pow.py loads chain/lib/librandomx.so; chain3/native/build_randomx.sh checks the pin)
RUN PIN="$(awk '$1 == "randomx" { print $2 }' node/vendor/PINS)" \
    && git clone -q https://github.com/tevador/RandomX node/vendor/randomx \
    && git -C node/vendor/randomx checkout -q "$PIN" \
    && sh chain3/native/build_randomx.sh \
    && rm -rf node/vendor/randomx chain3/native/build/randomx
COPY fetchers fetchers
ENV PYTHONUNBUFFERED=1 PYTHONDONTWRITEBYTECODE=1
CMD ["python3", "fetchers/deploy/start.py"]
