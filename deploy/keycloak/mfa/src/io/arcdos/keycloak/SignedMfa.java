package io.arcdos.keycloak;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.Base64;
import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;

final class SignedMfa {
    private static final String ALGORITHM = "HmacSHA256";
    private static final Base64.Encoder ENCODER = Base64.getUrlEncoder().withoutPadding();
    private static final SecureRandom RANDOM = new SecureRandom();
    private final SecretKeySpec key;

    SignedMfa(Path path) {
        try {
            String encoded = Files.readString(path).stripTrailing();
            byte[] raw = Base64.getUrlDecoder().decode(encoded);
            if (encoded.length() != 43 || raw.length != 32 || !encoded.equals(ENCODER.encodeToString(raw))) {
                throw new IllegalArgumentException("Expected a base64url-encoded 32-byte signing key");
            }
            key = new SecretKeySpec(raw, ALGORITHM);
        } catch (IOException | IllegalArgumentException e) {
            throw new IllegalStateException("Cannot load the ArcDOS MFA signing key", e);
        }
    }

    static long timestamp(String value) {
        try {
            return Long.parseLong(value);
        } catch (NullPointerException | NumberFormatException e) {
            return 0;
        }
    }

    String nonce() {
        byte[] bytes = new byte[16];
        RANDOM.nextBytes(bytes);
        return ENCODER.encodeToString(bytes);
    }

    String sign(String payload) {
        try {
            Mac mac = Mac.getInstance(ALGORITHM);
            mac.init(key);
            return ENCODER.encodeToString(mac.doFinal(payload.getBytes(StandardCharsets.UTF_8)));
        } catch (GeneralSecurityException e) {
            throw new IllegalStateException("Cannot sign ArcDOS MFA data", e);
        }
    }

    boolean verifies(String payload, String signature) {
        return signature.length() == 43 && MessageDigest.isEqual(
                sign(payload).getBytes(StandardCharsets.US_ASCII),
                signature.getBytes(StandardCharsets.UTF_8));
    }
}
