// Linux, OpenSSL 3. Single nonblocking steps only. Policy and clocks live in
// Rust/Rattle. The caller owns the records, this file owns their handles.
#include <arpa/inet.h>
#include <errno.h>
#include <poll.h>
#include <stdint.h>
#include <string.h>
#include <openssl/err.h>
#include <unistd.h>
#include <openssl/ssl.h>
#include <openssl/x509v3.h>

#if OPENSSL_VERSION_MAJOR != 3
#error "This adapter targets OpenSSL 3"
#endif

typedef struct { uintptr_t ctx; } roots;
typedef struct { uintptr_t ssl; int32_t fd; } session;
enum { FAILED = -1, CERTIFICATE = -2, AGAIN = -3 };

int pack_tls_roots(roots *r, const unsigned char *path) {
    if (r->ctx || path[4095]) return FAILED;
    SSL_CTX *ctx = SSL_CTX_new(TLS_client_method());
    if (!ctx) return FAILED;
    // Preserve authenticated EOF and return to the caller between control
    // records. Forbid renegotiation even if the system config permits it.
    SSL_CTX_clear_options(ctx, SSL_OP_IGNORE_UNEXPECTED_EOF);
    SSL_CTX_set_options(ctx, SSL_OP_NO_RENEGOTIATION);
    SSL_CTX_clear_mode(ctx, SSL_MODE_AUTO_RETRY | SSL_MODE_ENABLE_PARTIAL_WRITE);
    SSL_CTX_set_verify(ctx, SSL_VERIFY_PEER, NULL);
    SSL_CTX_set_session_cache_mode(ctx, SSL_SESS_CACHE_OFF);
    if (!SSL_CTX_set_min_proto_version(ctx, TLS1_2_VERSION) ||
        !SSL_CTX_load_verify_file(ctx, (const char *)path)) {
        SSL_CTX_free(ctx);
        return FAILED;
    }
    r->ctx = (uintptr_t)ctx;
    return 0;
}

void pack_tls_free_roots(roots *r) {
    SSL_CTX_free((SSL_CTX *)r->ctx);
    r->ctx = 0;
}

void pack_tls_close(session *s) {
    // SSL_set_fd uses BIO_NOCLOSE. Never block on a shutdown handshake.
    SSL_free((SSL *)s->ssl);
    if (s->fd >= 0) close(s->fd);
    s->ssl = 0;
    s->fd = -1;
}

int pack_tls_start(session *s, const roots *r, const unsigned char *name,
                   const unsigned char *ip, int family, uint16_t port) {
    if (s->ssl || s->fd >= 0 || !r->ctx || !name[0] || name[253]) return FAILED;
    SSL *ssl = SSL_new((SSL_CTX *)r->ctx);
    if (!ssl) return FAILED;
    s->ssl = (uintptr_t)ssl;
    SSL_set_hostflags(ssl, X509_CHECK_FLAG_NEVER_CHECK_SUBJECT |
                           X509_CHECK_FLAG_NO_PARTIAL_WILDCARDS);
    if (!SSL_set1_host(ssl, (const char *)name) ||
        !SSL_set_tlsext_host_name(ssl, (const char *)name)) return FAILED;
    // No ALPN offer, no early data, no resolver or proxy.
    struct sockaddr_in v4 = {.sin_family = AF_INET, .sin_port = htons(port)};
    struct sockaddr_in6 v6 = {.sin6_family = AF_INET6, .sin6_port = htons(port)};
    memcpy(&v4.sin_addr, ip, 4);
    memcpy(&v6.sin6_addr, ip, 16);
    int fd = socket(family == 4 ? AF_INET : AF_INET6,
                    SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (fd < 0) return FAILED;
    if (!SSL_set_fd(ssl, fd)) {
        close(fd);
        return FAILED;
    }
    int rc = family == 4 ? connect(fd, (struct sockaddr *)&v4, sizeof v4)
                         : connect(fd, (struct sockaddr *)&v6, sizeof v6);
    if (rc && errno != EINPROGRESS) {
        close(fd);
        return FAILED;
    }
    s->fd = fd;  // ownership transfers to Session::drop
    return rc ? AGAIN : 0;
}

static int wait_fd(int fd, short events, int ms) {
    struct pollfd p = {.fd = fd, .events = events};
    int rc = poll(&p, 1, ms);
    if (rc < 0 && errno != EINTR) return FAILED;
    return rc > 0 ? 0 : AGAIN;
}

int pack_tls_connected(session *s, int ms) {
    int rc = wait_fd(s->fd, POLLOUT, ms);
    if (rc) return rc;
    int err = 0;
    socklen_t len = sizeof err;
    return getsockopt(s->fd, SOL_SOCKET, SO_ERROR, &err, &len) || err ? FAILED : 0;
}

// op 0 handshake, 1 write, 2 read. Keep the same buffer and length on AGAIN.
// Only an authenticated close_notify counts as EOF, even for EOF-framed HTTP.
int pack_tls_step(session *s, int op, unsigned char *buf, int len, int ms) {
    SSL *ssl = (SSL *)s->ssl;
    if (!ssl || len <= 0 || len > 4096) return FAILED;
    ERR_clear_error();
    int rc = op == 0 ? SSL_connect(ssl) :
             op == 1 ? SSL_write(ssl, buf, len) : SSL_read(ssl, buf, len);
    if (rc > 0) return rc;
    int reason = SSL_get_error(ssl, rc);
    if (reason == SSL_ERROR_WANT_READ || reason == SSL_ERROR_WANT_WRITE) {
        short event = reason == SSL_ERROR_WANT_READ ? POLLIN : POLLOUT;
        return wait_fd(s->fd, event, ms) == FAILED ? FAILED : AGAIN;
    }
    if (op == 2 && reason == SSL_ERROR_ZERO_RETURN) return 0;
    return SSL_get_verify_result(ssl) == X509_V_OK ? FAILED : CERTIFICATE;
}
