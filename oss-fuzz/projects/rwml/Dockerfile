FROM gcr.io/oss-fuzz-base/base-builder-rust
RUN apt-get update && apt-get install -y libfontconfig1-dev pkg-config && rm -rf /var/lib/apt/lists/*
RUN git clone --depth 1 https://github.com/HyunjoJung/rwml rwml
WORKDIR rwml
COPY build.sh $SRC/
