FROM ubuntu:24.04@sha256:168a88cc61bdd95c8f871e3903d4e0a525e340c2b28a70dadd6d1503ecc7c391

ARG RUNNER_VERSION=2.338.2
ARG RUNNER_SHA256=baebf204307bac6193480852732f0aba2ae97b6c5597c244f4d5558390147c40

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential ca-certificates curl gh git jq make mold pkg-config \
        python3 rustup unzip valgrind zstd \
    && rm -rf /var/lib/apt/lists/*

RUN curl -fsSL -o /tmp/runner.tar.gz \
        "https://github.com/actions/runner/releases/download/v${RUNNER_VERSION}/actions-runner-linux-x64-${RUNNER_VERSION}.tar.gz" \
    && echo "${RUNNER_SHA256}  /tmp/runner.tar.gz" | sha256sum -c - \
    && mkdir /opt/runner \
    && tar -xzf /tmp/runner.tar.gz -C /opt/runner \
    && rm /tmp/runner.tar.gz \
    && /opt/runner/bin/installdependencies.sh \
    && rm -rf /var/lib/apt/lists/*

RUN userdel -r ubuntu \
    && useradd -m -u 1000 -s /bin/bash runner \
    && chown runner:runner /opt/runner \
    && install -d -o runner -g runner /opt/runner/_diag /overlay /store

COPY --chmod=0755 entrypoint.sh job-started.sh prcache-helper.sh diag-helper.sh /usr/local/libexec/soothfast-runner/

USER runner
WORKDIR /opt/runner
ENTRYPOINT ["/usr/local/libexec/soothfast-runner/entrypoint.sh"]
