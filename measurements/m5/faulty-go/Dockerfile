# Sandbox only: go-v0.52 behind a wrapper that injects failures (see fault.sh)
FROM transport-implementations-go-v0.52
COPY fault.sh /fault.sh
RUN chmod +x /fault.sh
ENTRYPOINT ["/fault.sh"]
