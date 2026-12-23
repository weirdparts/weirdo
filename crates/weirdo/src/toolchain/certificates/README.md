# Cargo certificate bundle

The installer serializes `webpki-root-certs` 1.0.11's Mozilla root certificates to
PEM for the managed Cargo/libcurl. The Rust downloader uses `webpki-roots` from
the same upstream release. Both packages are pinned by Cargo.lock and covered
by the included CDLA-Permissive-2.0 license.

This removes a dependency on Linux's optional ca-certificates OS package.
TLS verification remains enabled. An explicit CARGO_HTTP_CAINFO or SSL_CERT_FILE
is preserved for users with a separately managed trust store.
