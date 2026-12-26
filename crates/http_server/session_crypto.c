// Fixed-size synchronous calls. No buffer is retained or allocated by this bridge.
#include <openssl/crypto.h>
#include <openssl/evp.h>
#include <openssl/rand.h>

int pack_session_random(unsigned char out[32]) {
    return RAND_priv_bytes(out, 32) == 1;
}

int pack_session_digest(const unsigned char token[64], unsigned char out[32]) {
    size_t written = 0;
    return EVP_Q_digest(NULL, "SHA256", NULL, token, 64, out, &written) == 1
        && written == 32;
}

int pack_session_equal(const unsigned char a[32], const unsigned char b[32]) {
    return CRYPTO_memcmp(a, b, 32) == 0;
}
