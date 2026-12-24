interface Window {
  htmx?: {
    process?: (el: Element) => void;
  };
  hbToast?: (message: unknown) => void;
  hbPushSubscription?: PushSubscription | null;
}

interface NetworkInformationLike {
  saveData?: boolean;
  effectiveType?: string;
}

interface Navigator {
  connection?: NetworkInformationLike;
  mozConnection?: NetworkInformationLike;
  webkitConnection?: NetworkInformationLike;
  clearAppBadge?: () => Promise<void>;
  setAppBadge?: (count?: number) => Promise<void>;
  standalone?: boolean;
}

interface BeforeInstallPromptEvent extends Event {
  prompt(): Promise<void>;
  userChoice: Promise<{ outcome: "accepted" | "dismissed" }>;
}
