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
