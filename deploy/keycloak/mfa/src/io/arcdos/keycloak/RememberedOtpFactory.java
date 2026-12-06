package io.arcdos.keycloak;

import java.nio.file.Path;
import org.keycloak.Config;
import org.keycloak.authentication.Authenticator;
import org.keycloak.authentication.authenticators.browser.OTPFormAuthenticatorFactory;
import org.keycloak.models.KeycloakSession;

public final class RememberedOtpFactory extends OTPFormAuthenticatorFactory {
    private RememberedOtp authenticator;

    @Override
    public void init(Config.Scope config) {
        String path = System.getenv("ARCDOS_MFA_SIGNING_KEY_FILE");
        authenticator = new RememberedOtp(path == null ? null : new SignedMfa(Path.of(path)));
    }

    @Override
    public Authenticator create(KeycloakSession session) {
        return authenticator;
    }

    @Override
    public String getId() {
        return "arcdos-remembered-otp";
    }

    @Override
    public String getDisplayType() {
        return "ArcDOS remembered OTP";
    }

    @Override
    public String getHelpText() {
        return "Requires OTP unless an ArcDOS sign-in can reuse a previous OTP on this browser.";
    }
}
