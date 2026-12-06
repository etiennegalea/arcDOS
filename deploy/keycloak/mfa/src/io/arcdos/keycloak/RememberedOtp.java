package io.arcdos.keycloak;

import jakarta.ws.rs.core.Cookie;
import jakarta.ws.rs.core.NewCookie;
import java.util.Locale;
import java.util.Set;
import java.util.stream.Collectors;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.FlowStatus;
import org.keycloak.authentication.authenticators.browser.OTPFormAuthenticator;
import org.keycloak.common.util.Time;
import org.keycloak.models.ClientModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.credential.OTPCredentialModel;
import org.keycloak.protocol.oidc.OIDCAdvancedConfigWrapper;
import org.keycloak.protocol.oidc.endpoints.AuthorizationEndpoint;
import org.keycloak.services.Urls;

/** Reuse a browser's verified OTP only after the password execution identifies its owner. */
final class RememberedOtp extends OTPFormAuthenticator {
    static final String ENABLED = "arcdos.mfa.enforce";
    static final String DEADLINE = "arcdos_mfa_deadline";
    static final long LIFETIME = 30 * 24 * 60 * 60L;
    private static final String COUNTRY_ATTRIBUTE = "arcdos_mfa_country";
    private static final String COUNTRY_NOTE = "arcdos_verified_ingress_country";
    private static final String UNKNOWN = "-";
    private static final long COUNTRY_LIFETIME = 10 * 60L;
    private static final Set<String> COUNTRIES = Set.of(Locale.getISOCountries());
    private final SignedMfa signed;

    RememberedOtp(SignedMfa signed) {
        this.signed = signed;
    }

    static boolean enabled(ClientModel client) {
        return "true".equals(client.getAttribute(ENABLED));
    }

    @Override
    public void authenticate(AuthenticationFlowContext context) {
        var session = context.getAuthenticationSession();
        long now = Time.currentTimeSeconds();
        String country = country(context, now);
        session.removeAuthNote(COUNTRY_NOTE);
        if (country != null) {
            session.setAuthNote(COUNTRY_NOTE, country);
            long deadline = rememberedDeadline(context, now);
            String previous = context.getUser().getFirstAttribute(COUNTRY_ATTRIBUTE);
            boolean changed = previous != null && !UNKNOWN.equals(country) && !country.equals(previous);
            if (deadline > now && !changed) {
                session.setClientNote(DEADLINE, Long.toString(deadline));
                context.success();
                return;
            }
        }
        super.authenticate(context);
    }

    @Override
    public void action(AuthenticationFlowContext context) {
        super.action(context);
        if (context.getStatus() != FlowStatus.SUCCESS) {
            return;
        }
        var session = context.getAuthenticationSession();
        long now = Time.currentTimeSeconds();
        session.setClientNote(DEADLINE, Long.toString(now + LIFETIME));
        String country = session.getAuthNote(COUNTRY_NOTE);
        if (country == null || signed == null) {
            return;
        }
        if (!UNKNOWN.equals(country)) {
            context.getUser().setSingleAttribute(COUNTRY_ATTRIBUTE, country);
        }
        String evidence = now + "." + signed.nonce();
        var cookie = new NewCookie.Builder(cookieName(context))
                .value(evidence + "." + signed.sign(devicePayload(context, evidence)))
                .path("/").secure(true).httpOnly(true).sameSite(NewCookie.SameSite.LAX)
                .maxAge((int) LIFETIME).build();
        context.getSession().getContext().getHttpResponse().setCookieIfAbsent(cookie);
    }

    @Override
    public void setRequiredActions(KeycloakSession session, RealmModel realm, UserModel user) {
        super.setRequiredActions(session, realm, user);
        // Keycloak gates code issuance on completion of Configure OTP. Its setup action
        // grants a bounded session but creates no device cookie. The next OTP form does.
        var authentication = session.getContext().getAuthenticationSession();
        if (authentication != null) {
            authentication.setClientNote(DEADLINE, Long.toString(Time.currentTimeSeconds() + LIFETIME));
        }
    }

    private String country(AuthenticationFlowContext context, long now) {
        var session = context.getAuthenticationSession();
        if (signed == null || !enabled(session.getClient()) ||
                !OIDCAdvancedConfigWrapper.fromClientModel(session.getClient()).isUseRefreshToken()) {
            return null;
        }
        String proof = session.getClientNote(AuthorizationEndpoint.LOGIN_SESSION_NOTE_ADDITIONAL_REQ_PARAMS_PREFIX
                + "arcdos_mfa");
        String state = session.getClientNote("state");
        String challenge = session.getClientNote("code_challenge");
        if (proof == null || proof.length() > 70 || state == null || challenge == null ||
                !"S256".equals(session.getClientNote("code_challenge_method"))) {
            return null;
        }
        String[] parts = proof.split("\\.", -1);
        if (parts.length != 3) {
            return null;
        }
        long issued = SignedMfa.timestamp(parts[0]);
        if (issued <= 0 || issued > now + 30 || now - issued >= COUNTRY_LIFETIME) {
            return null;
        }
        String issuer = Urls.realmIssuer(context.getUriInfo().getBaseUri(), context.getRealm().getName());
        String payload = String.join("\n", "arcdos-country-v1", issuer, session.getClient().getClientId(),
                state, challenge, parts[0], parts[1]);
        if (!signed.verifies(payload, parts[2])) {
            return null;
        }
        return COUNTRIES.contains(parts[1]) ? parts[1] : UNKNOWN;
    }

    private long rememberedDeadline(AuthenticationFlowContext context, long now) {
        Cookie cookie = context.getHttpRequest().getHttpHeaders().getCookies().get(cookieName(context));
        if (cookie == null || cookie.getValue().length() > 85) {
            return 0;
        }
        String[] parts = cookie.getValue().split("\\.", -1);
        if (parts.length != 3) {
            return 0;
        }
        long verified = SignedMfa.timestamp(parts[0]);
        if (verified <= 0 || verified > now || now - verified >= LIFETIME) {
            return 0;
        }
        return signed.verifies(devicePayload(context, parts[0] + "." + parts[1]), parts[2])
                ? verified + LIFETIME : 0;
    }

    private String devicePayload(AuthenticationFlowContext context, String evidence) {
        String otpCredentials = context.getUser().credentialManager()
                .getStoredCredentialsByTypeStream(OTPCredentialModel.TYPE)
                .map(credential -> credential.getId()).sorted().collect(Collectors.joining("\n"));
        return String.join("\n", "arcdos-device-v1", context.getRealm().getId(),
                context.getAuthenticationSession().getClient().getId(),
                context.getUser().getId(), evidence, otpCredentials);
    }

    private String cookieName(AuthenticationFlowContext context) {
        String signature = signed.sign(String.join("\n", "arcdos-cookie-name-v1",
                context.getRealm().getId(), context.getAuthenticationSession().getClient().getId()));
        return "__Host-arcdos-mfa-" + signature.substring(0, 16);
    }
}
