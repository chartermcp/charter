# syntax=docker/dockerfile:1

# Nothing compiles here. The binary is cross-compiled to a static musl target
# first — by the release workflow, or locally with `just dist` — and this file
# only lays it into a minimal base. That is what makes a multi-arch manifest
# cheap: no QEMU, no per-arch Rust build inside the image.
#
# Build it with dist/charter-amd64 and dist/charter-arm64 in place:
#   docker buildx build --platform linux/amd64,linux/arm64 .

# `static` rather than `cc`: the musl binaries link nothing at runtime, so
# there is no libc to provide. Runs as non-root.
FROM gcr.io/distroless/static-debian12:nonroot

# Set by buildx per platform ("amd64" / "arm64"), which is why the artifacts are
# named by Docker arch rather than by Rust target triple.
ARG TARGETARCH
COPY dist/charter-${TARGETARCH} /usr/local/bin/charter

# `serve` binds 0.0.0.0:3000 by default.
EXPOSE 3000

# Distroless has no shell or curl, so the binary probes on its own behalf.
# `charter health` checks DATABASE_URL is set; `--connect` would also ping the
# database, which is a readiness question rather than a liveness one and is
# left to the orchestrator.
HEALTHCHECK --interval=30s --timeout=3s --start-period=15s --retries=3 \
    CMD ["/usr/local/bin/charter", "health"]

# `serve` requires DATABASE_URL in the environment (inject at `docker run`
# time); it applies the schema on start. Override CMD for other roles, e.g.
# ["work"].
ENTRYPOINT ["/usr/local/bin/charter"]
CMD ["serve"]
