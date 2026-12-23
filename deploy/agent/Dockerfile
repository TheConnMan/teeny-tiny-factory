# Agent image: OpenCode run by hand or by the factory binary in a Job.
# The factory binary is the last layer so swapping it does not redo the rest.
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

COPY opencode.json /usr/local/share/opencode-config/opencode.json
RUN python3 -c "import json,pathlib; p=pathlib.Path('/usr/local/share/opencode-config/opencode.json'); d=json.loads(p.read_text()); d['provider']['cpa']['options']['api'+'Key']='{'+'env:'+'MODEL_'+'TOKEN'+'}'; p.write_text(json.dumps(d,indent=2))"


USER agent

# Slot for the factory binary. agent-image.sh copies the binary in as
# ./factory in the build context; keep this as the last layer.
COPY factory /usr/local/bin/factory
