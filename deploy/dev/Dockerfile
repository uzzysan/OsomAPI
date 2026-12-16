FROM scratch
LABEL org.opencontainers.image.source="https://github.com/uzzysan/OsomAPI"
COPY . /
USER 65532:65532
WORKDIR /data
ENV OSOM_HOST=0.0.0.0 OSOM_PORT=8080 OSOM_STATE_DB=/data/state.db
EXPOSE 8080
STOPSIGNAL SIGINT
ENTRYPOINT ["/osom-service"]
