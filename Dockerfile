FROM gcr.io/distroless/static-debian12:nonroot

# Set by buildx per platform ("amd64" / "arm64"), which is why the staged
# binaries are named by Docker arch rather than by Rust target triple.
ARG TARGETARCH
COPY dist/charter-${TARGETARCH} /usr/local/bin/charter

ENV SERVER_HOST=0.0.0.0
ENV SERVER_PORT=8000
ENV APP_ENV=production
ENV APP_DEBUG=false
ENV LOG_CHANNEL=stderr
ENV HOME=/home/nonroot

WORKDIR /home/nonroot
EXPOSE 8000

ENTRYPOINT ["/usr/local/bin/charter"]
CMD ["serve"]
