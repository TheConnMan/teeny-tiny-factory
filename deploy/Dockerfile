FROM ubuntu:24.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends git curl ca-certificates jq openssl python3 python3-jwt python3-cryptography python3-requests && rm -rf /var/lib/apt/lists/*
COPY ttf kubectl start-worker /usr/local/bin/
COPY kubeconfig /etc/ttf-kubeconfig
RUN printf 'build-test' | ttf hash-password >/dev/null
ENTRYPOINT ["/usr/local/bin/start-worker"]
