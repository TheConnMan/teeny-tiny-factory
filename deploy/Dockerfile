FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends git ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd -g 1000 factory \
 && useradd -u 1000 -g 1000 -m factory \
 && mkdir -p /data /secrets \
 && chown factory:factory /data
COPY factory /usr/local/bin/factory
USER 1000:1000
WORKDIR /data
EXPOSE 8080 8081 8082
ENTRYPOINT ["/usr/local/bin/factory"]
