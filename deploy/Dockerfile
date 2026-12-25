FROM python:3.12-slim
ARG TF_VERSION=dev
ENV TF_VERSION=${TF_VERSION}
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
COPY factory/ factory/
COPY web/static/ web/static/
USER 1000:1000
EXPOSE 8080 8081
ENTRYPOINT ["python3", "-B", "-m", "factory.main"]
