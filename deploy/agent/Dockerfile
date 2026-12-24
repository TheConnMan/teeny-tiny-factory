# Isolated worker. Build with the project root as context.
FROM debian:bookworm-slim

ARG OPENCODE_VERSION=2.6.7

ENV DEBIAN_FRONTEND=noninteractive \
    HOME=/home/agent \
    OPENCODE_DISABLE_AUTOUPDATE=1 \
    OPENCODE_DISABLE_MODELS_FETCH=1 \
    OPENCODE_DISABLE_FREE_MODELS=1 \
    OPENCODE_RIPGREP_PATH=/usr/bin/rg

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      bash \
      ca-certificates \
      curl \
      git \
      nodejs \
      npm \
      procps \
      python3 \
      python3-pytest \
      ripgrep \
 && rm -rf /var/lib/apt/lists/*

RUN curl -fsSL "https://github.com/anomalyco/opencode/releases/download/v${OPENCODE_VERSION}/opencode-linux-x64.tar.gz" \
      -o /tmp/opencode.tar.gz \
 && tar -xzf /tmp/opencode.tar.gz -C /usr/local/bin opencode \
 && chmod 0755 /usr/local/bin/opencode \
 && rm /tmp/opencode.tar.gz \
 && opencode --version

RUN useradd --create-home --uid 1000 agent \
 && mkdir -p /usr/local/share/opencode-config \
             /home/agent/.config/opencode \
             /work \
 && chown -R agent:agent /home/agent /work

COPY factory/worker.py /app/factory/worker.py
USER agent
ENTRYPOINT ["python3", "/app/factory/worker.py"]
