import { useQueryClient } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { useEffect, useRef, useState } from 'react';
import { useNavigate } from '@tanstack/react-router';
import { Button } from '@/components/ui/button';
import { dismissTesterWelcomeGuide } from '@/components/TesterWelcomeDialog';
import {
  isPassportExpired,
  loadStoredPassport,
  parseAuthError,
  parseTokenFromLocationHash,
  storePassport,
  takeReturnTo,
} from '@/lib/auth';
import { useAuthStore } from '@/stores/auth';
import { useI18n } from '@/i18n/I18nProvider';

export function AuthCallback() {
  const navigate = useNavigate();
  const setPassport = useAuthStore((s) => s.setPassport);
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const [failed, setFailed] = useState(false);
  const handledRef = useRef(false);

  useEffect(() => {
    if (handledRef.current) return;
    handledRef.current = true;

    // Silent sign-in without an identity-provider session: back to where the
    // user was, signed out, without an error screen.
    if (parseAuthError(window.location.search, window.location.hash) === 'login_required') {
      window.history.replaceState(null, '', window.location.pathname);
      void navigate({ to: takeReturnTo() as '/', replace: true });
      return;
    }

    const fromHash = parseTokenFromLocationHash(window.location.hash);
    const stored = loadStoredPassport();
    const token =
      fromHash ?? (stored && !isPassportExpired(stored) ? stored : null);

    if (!token) {
      setFailed(true);
      return;
    }

    storePassport(token);
    setPassport(token);
    void queryClient.invalidateQueries({ queryKey: ['workspaces'] });
    dismissTesterWelcomeGuide();
    window.history.replaceState(null, '', window.location.pathname + window.location.search);
    void navigate({ to: takeReturnTo() as '/', replace: true });
  }, [navigate, queryClient, setPassport]);

  if (failed) {
    return (
      <div className="flex min-h-screen flex-col items-center justify-center gap-4 bg-background p-6 text-center">
        <div>
          <p className="font-medium">{t('auth.signInFailed')}</p>
          <p className="mt-2 text-sm text-muted-foreground max-w-md">{t('auth.signInFailedHint')}</p>
        </div>
        <Button asChild variant="default">
          <Link to={'/settings' as any}>{t('auth.tryAgain')}</Link>
        </Button>
      </div>
    );
  }

  return (
    <div className="flex min-h-screen items-center justify-center bg-background p-6">
      <p className="text-muted-foreground text-sm">{t('auth.completingSignIn')}</p>
    </div>
  );
}
