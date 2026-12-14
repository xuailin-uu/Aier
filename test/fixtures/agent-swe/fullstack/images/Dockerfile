ARG NODE_IMAGE=node:24-bookworm
ARG PYTHON_IMAGE=python:3.12-bookworm
ARG JAVA_IMAGE=maven:3-eclipse-temurin-21
ARG GO_IMAGE=golang:1.25-bookworm

FROM ${NODE_IMAGE} AS node
ENV COREPACK_HOME=/opt/bench/corepack
COPY react.json /opt/bench/react/package.json
COPY vue.json /opt/bench/vue/package.json
RUN corepack enable pnpm && corepack install --global pnpm@11.14.0 \
    && cd /opt/bench/react && pnpm install --ignore-scripts --lockfile-only \
    && pnpm fetch --store-dir /opt/bench/pnpm-store \
    && cd /opt/bench/vue && pnpm install --ignore-scripts --lockfile-only \
    && pnpm fetch --store-dir /opt/bench/pnpm-store \
    && chmod -R a+rX /opt/bench

# Let the pinned pnpm generate its own policy verification records in a
# trusted build stage. Its verification cache follows the lockfile hash.
FROM node AS pnpm-verification
ENV XDG_CACHE_HOME=/opt/bench/verification
COPY pnpm-workspace.yaml /opt/bench/react/pnpm-workspace.yaml
COPY pnpm-workspace.yaml /opt/bench/vue/pnpm-workspace.yaml
RUN cd /opt/bench/react && pnpm install --frozen-lockfile --ignore-scripts --store-dir /opt/bench/pnpm-store \
    && cd /opt/bench/vue && pnpm install --frozen-lockfile --ignore-scripts --store-dir /opt/bench/pnpm-store \
    && test -s /opt/bench/verification/pnpm/lockfile-verified.jsonl

FROM ${PYTHON_IMAGE} AS python
COPY --from=node /opt/bench /opt/bench
COPY --from=node /usr/local/bin/node /usr/local/bin/corepack /usr/local/bin/pnpm /usr/local/bin/
COPY --from=node /usr/local/lib/node_modules/corepack /usr/local/lib/node_modules/corepack
ENV COREPACK_HOME=/opt/bench/corepack COREPACK_ENABLE_NETWORK=0 PIP_NO_INDEX=1 PIP_FIND_LINKS=/opt/bench/wheels
COPY requirements.txt /opt/bench/requirements.txt
RUN PIP_NO_INDEX=0 python -m pip wheel --wheel-dir /opt/bench/wheels -r /opt/bench/requirements.txt
RUN --network=none ln -sfn ../lib/node_modules/corepack/dist/pnpm.js /usr/local/bin/pnpm \
    && ln -sfn ../lib/node_modules/corepack/dist/corepack.js /usr/local/bin/corepack \
    && pnpm --version
COPY pnpm-workspace.yaml /opt/bench/pnpm-workspace.yaml
COPY --from=pnpm-verification --chmod=0444 /opt/bench/verification/pnpm/lockfile-verified.jsonl /opt/bench/pnpm-lockfile-verified.jsonl

FROM ${JAVA_IMAGE} AS java
COPY --from=node /opt/bench /opt/bench
COPY --from=node /usr/local/bin/node /usr/local/bin/corepack /usr/local/bin/pnpm /usr/local/bin/
COPY --from=node /usr/local/lib/node_modules/corepack /usr/local/lib/node_modules/corepack
ENV COREPACK_HOME=/opt/bench/corepack COREPACK_ENABLE_NETWORK=0 MAVEN_CONFIG=/tmp/home/.m2
RUN command -v git || (apt-get update && apt-get install -y --no-install-recommends git && rm -rf /var/lib/apt/lists/*)
COPY pom.xml /opt/bench/java/pom.xml
RUN mkdir -p /opt/bench/java/src/main/java/bench \
    && printf '%s\n' 'package bench; import org.springframework.boot.SpringApplication; import org.springframework.boot.autoconfigure.SpringBootApplication; @SpringBootApplication public class Main { public static void main(String[] args) { SpringApplication.run(Main.class,args); } }' > /opt/bench/java/src/main/java/bench/Main.java \
    && mvn -B -q -Dmaven.repo.local=/opt/bench/maven -f /opt/bench/java/pom.xml package dependency:go-offline \
    && rm -rf /opt/bench/java/src /opt/bench/java/target \
    && chmod -R a+rX /opt/bench
RUN --network=none ln -sfn ../lib/node_modules/corepack/dist/pnpm.js /usr/local/bin/pnpm \
    && ln -sfn ../lib/node_modules/corepack/dist/corepack.js /usr/local/bin/corepack \
    && pnpm --version
COPY pnpm-workspace.yaml /opt/bench/pnpm-workspace.yaml
COPY --from=pnpm-verification --chmod=0444 /opt/bench/verification/pnpm/lockfile-verified.jsonl /opt/bench/pnpm-lockfile-verified.jsonl

FROM ${GO_IMAGE} AS go
COPY --from=node /opt/bench /opt/bench
COPY --from=node /usr/local/bin/node /usr/local/bin/corepack /usr/local/bin/pnpm /usr/local/bin/
COPY --from=node /usr/local/lib/node_modules/corepack /usr/local/lib/node_modules/corepack
ENV COREPACK_HOME=/opt/bench/corepack COREPACK_ENABLE_NETWORK=0 GOMODCACHE=/opt/bench/gomod GOCACHE=/tmp/gocache
COPY go.mod /opt/bench/go/go.mod
RUN cd /opt/bench/go \
    && printf '%s\n' 'package main' 'import (_ "github.com/jackc/pgx/v5/pgxpool"; _ "github.com/redis/go-redis/v9")' 'func main(){}' > main.go \
    && go mod tidy && go mod download all && chmod -R a+rX /opt/bench
ENV GOPROXY=off GOSUMDB=off GOTOOLCHAIN=local
RUN --network=none ln -sfn ../lib/node_modules/corepack/dist/pnpm.js /usr/local/bin/pnpm \
    && ln -sfn ../lib/node_modules/corepack/dist/corepack.js /usr/local/bin/corepack \
    && pnpm --version
COPY pnpm-workspace.yaml /opt/bench/pnpm-workspace.yaml
COPY --from=pnpm-verification --chmod=0444 /opt/bench/verification/pnpm/lockfile-verified.jsonl /opt/bench/pnpm-lockfile-verified.jsonl
