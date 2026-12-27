// Borrow fixed buffers for one call. Return -1 for any provider failure.
#include <openssl/crypto.h>
#include <openssl/evp.h>

int pack_webhook_v1(const unsigned char key[32], const unsigned char data[16534],
                    size_t len, const unsigned char signature[44]) {
    unsigned char mac[32], encoded[45];
    size_t written = 0;
    if (len > 16534 ||
        !EVP_Q_mac(NULL, "HMAC", NULL, "SHA256", NULL, key, 32, data, len,
                   mac, sizeof mac, &written) ||
        written != sizeof mac || EVP_EncodeBlock(encoded, mac, 32) != 44)
        return -1;
    return CRYPTO_memcmp(encoded, signature, 44) == 0;
}
