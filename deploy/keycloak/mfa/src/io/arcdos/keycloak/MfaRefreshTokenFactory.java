package io.arcdos.keycloak;

import org.keycloak.OAuthErrorException;
import org.keycloak.common.util.Time;
import org.keycloak.models.KeycloakSession;
import org.keycloak.protocol.oidc.TokenManager.AccessTokenResponseBuilder;
import org.keycloak.protocol.oidc.refresh.DefaultRefreshTokenProvider;
import org.keycloak.protocol.oidc.refresh.DefaultRefreshTokenProviderFactory;
import org.keycloak.protocol.oidc.refresh.InitialRefreshTokenContext;
import org.keycloak.protocol.oidc.refresh.RefreshTokenContext;
import org.keycloak.protocol.oidc.refresh.RefreshTokenException;
import org.keycloak.protocol.oidc.refresh.RefreshTokenProvider;
import org.keycloak.representations.JsonWebToken;
import org.keycloak.representations.RefreshToken;

/** Cap online and offline tokens at the deadline from the original authentication. */
public final class MfaRefreshTokenFactory extends DefaultRefreshTokenProviderFactory {
    private static final String DEADLINE = RememberedOtp.DEADLINE;
    private static final String REQUEST_DEADLINE = MfaRefreshTokenFactory.class.getName() + ".deadline";
    private static final String REAUTHENTICATE = "ArcDOS requires a new sign-in";

    @Override
    public String getId() {
        return "arcdos-mfa-refresh-token";
    }

    @Override
    public int order() {
        return 100;
    }

    @Override
    public RefreshTokenProvider create(KeycloakSession session) {
        return new DefaultRefreshTokenProvider(session) {
            @Override
            public boolean supports(InitialRefreshTokenContext context) {
                return RememberedOtp.enabled(context.clientSessionCtx().getClientSession().getClient());
            }

            @Override
            public boolean supports(RefreshTokenContext context) {
                return RememberedOtp.enabled(context.grantContext().getClient()) && super.supports(context);
            }

            @Override
            public RefreshToken generateRefreshToken(InitialRefreshTokenContext context) {
                Long original = session.getAttribute(REQUEST_DEADLINE, Long.class);
                long deadline = original != null ? original : SignedMfa.timestamp(
                        context.clientSessionCtx().getClientSession().getNote(DEADLINE));
                if (deadline <= Time.currentTimeSeconds()) {
                    throw new RefreshTokenException(OAuthErrorException.INVALID_GRANT, REAUTHENTICATE);
                }
                cap(context.responseBuilder().getAccessToken(), deadline);
                RefreshToken refresh = super.generateRefreshToken(context);
                cap(refresh, deadline);
                refresh.setOtherClaims(DEADLINE, deadline);
                return refresh;
            }

            @Override
            public AccessTokenResponseBuilder refreshAccessToken(RefreshTokenContext context)
                    throws OAuthErrorException {
                Object claim = context.oldRefreshToken().getOtherClaims().get(DEADLINE);
                if (!(claim instanceof Number original) || original.longValue() <= Time.currentTimeSeconds()) {
                    throw new OAuthErrorException(OAuthErrorException.INVALID_GRANT, REAUTHENTICATE);
                }
                // Refresh tokens carry their own bound. A later login can update session notes
                // without extending tokens that were issued before it.
                session.setAttribute(REQUEST_DEADLINE, original.longValue());
                return super.refreshAccessToken(context);
            }
        };
    }

    private static void cap(JsonWebToken token, long deadline) {
        Long expires = token.getExp();
        token.exp(expires == null || expires == 0 ? deadline : Math.min(expires, deadline));
    }
}
