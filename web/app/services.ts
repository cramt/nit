import { actions } from "../commands/actions";
import { ActionRegistry, IActionRegistry } from "../platform/actionRegistry";
import { AgentService, IAgentService } from "../platform/agentService";
import { api, base } from "../platform/api";
import { BaseService, IBaseService } from "../platform/baseService";
import { browserClipboardEnvironment, ClipboardService, IClipboardService } from "../platform/clipboardService";
import { browserConnectionEnvironment, ConnectionService, IConnectionService } from "../platform/connectionService";
import { browserDraftBackups } from "../platform/draftSaver";
import { DraftsService, IDraftsService } from "../platform/draftsService";
import { GitHubService, IGitHubService } from "../platform/gitHubService";
import { HoverService, IHoverService } from "../platform/hoverService";
import { ServiceCollection } from "../platform/instantiation";
import { IJobService, JobService } from "../platform/jobService";
import { browserOldBindingStorage, IKeybindingService, KeybindingService } from "../platform/keybindingService";
import { browserLayoutEnvironment, ILayoutService, LayoutService } from "../platform/layoutService";
import { ILicenseService, LicenseService } from "../platform/licenseService";
import { browserLiveEnvironment, ILiveService, LiveService } from "../platform/liveService";
import { ILoginOfferService, LoginOfferService } from "../platform/loginOfferService";
import { ILookupService, LookupService } from "../platform/lookupService";
import { browserNavigationEnvironment, INavigationService, NavigationService } from "../platform/navigationService";
import { INotificationService, NotificationService } from "../platform/notificationService";
import { IPreferencesService, PreferencesService } from "../platform/preferencesService";
import { hoverQuery, identifiersQuery, queryClient } from "../platform/query";
import { questions } from "../platform/questions";
import { browserSummaryStore, IReviewPostService, ReviewPostService } from "../platform/reviewPostService";
import { IReviewService, ReviewService } from "../platform/reviewService";
import { getState, setState, store } from "../platform/state";
import { ISuggestionService, SuggestionService } from "../platform/suggestionService";
import { browserThemeEnvironment, IThemeService, type SavedTheme, ThemeService } from "../platform/themeService";
import { ITokenLinkService, TokenLinkService } from "../platform/tokenLinkService";
import { IUpdateService, UpdateService } from "../platform/updateService";
import { IViewedService, ViewedService } from "../platform/viewedService";
import { packageOf } from "../review/PackageCard";

/**
 * Makes the page's services in the order they depend on each other, by hand: each is given the
 * ones it uses. main.tsx owns the result and disposes it before a hot update makes them afresh.
 */
export function createServices(): ServiceCollection {
  const services = new ServiceCollection();

  const notifications = services.set(INotificationService, new NotificationService());
  services.set(IClipboardService, new ClipboardService(notifications, browserClipboardEnvironment()));
  const connection = services.set(IConnectionService, new ConnectionService(store, browserConnectionEnvironment()));
  const loginOffer = services.set(ILoginOfferService, new LoginOfferService(notifications, api));
  const updates = services.set(IUpdateService, new UpdateService(notifications, { get: getState, set: setState }));
  // The saved choice comes with the page (the server writes it into the boot script).
  const savedTheme = (window as { nitTheme?: SavedTheme | null }).nitTheme ?? null;
  const themes = services.set(
    IThemeService,
    new ThemeService(notifications, api.saveTheme, savedTheme, browserThemeEnvironment()),
  );
  const preferences = services.set(
    IPreferencesService,
    new PreferencesService(store, api.savePrefs, notifications, queryClient),
  );
  services.set(ILayoutService, new LayoutService(store, api.saveLayout, queryClient, browserLayoutEnvironment()));

  // Drafts whose save or delete is on its way: the review's reloads leave them as they are.
  const draftsInFlight = { unsaved: new Set<string>(), deleted: new Set<string>() };
  const gitHub = services.set(IGitHubService, new GitHubService(store, api, notifications));
  const review = services.set(
    IReviewService,
    new ReviewService(store, api, queryClient, notifications, preferences, draftsInFlight, gitHub),
  );
  const drafts = services.set(
    IDraftsService,
    new DraftsService(store, api, review, notifications, draftsInFlight, browserDraftBackups()),
  );
  services.set(ISuggestionService, new SuggestionService(store, review, drafts, notifications));
  const viewed = services.set(IViewedService, new ViewedService(store, api.setViewed, notifications, review));
  const navigation = services.set(
    INavigationService,
    new NavigationService(store, review, api, notifications, browserNavigationEnvironment()),
  );
  services.set(ILookupService, new LookupService(store, api, navigation));
  const reviewPost = services.set(
    IReviewPostService,
    new ReviewPostService(
      store,
      api,
      drafts,
      review,
      gitHub,
      notifications,
      browserSummaryStore(`nit:review-summary:${base}`),
      (id) => browserSummaryStore(`nit:review-summary:/r/${id}`),
      () => void loginOffer.offer(),
    ),
  );
  services.set(
    IBaseService,
    new BaseService(store, api, drafts, reviewPost, notifications, (id) => location.assign(`/r/${id}/`)),
  );
  const license = services.set(ILicenseService, new LicenseService(store, api.license, (m) => notifications.notify(m)));
  const agent = services.set(IAgentService, new AgentService(store, api, notifications, review, license, drafts));
  const jobs = services.set(
    IJobService,
    new JobService(store, api, notifications, review, drafts, navigation, license, preferences),
  );
  services.set(
    ILiveService,
    new LiveService(
      store,
      themes,
      preferences,
      updates,
      gitHub,
      queryClient,
      // A pass is the agent's; a job (and its streamed answer) is the job service's.
      {
        catchUp: () => {
          agent.catchUp();
          jobs.catchUp();
        },
        handleEvent: (event) => (event.type === "job" || event.type === "delta" ? jobs : agent).handleEvent(event),
      },
      browserLiveEnvironment(`ws://${location.host}${base}/api/live`),
      viewed,
      connection,
      drafts,
      questions,
    ),
  );

  const hover = services.set(
    IHoverService,
    new HoverService((at, col) => queryClient.fetchQuery(hoverQuery(getState().rev, at, col)).catch(() => null)),
  );
  services.set(
    ITokenLinkService,
    new TokenLinkService(
      hover,
      (at) => queryClient.ensureQueryData(identifiersQuery(getState().rev, at)),
      (element, path, col) => !!packageOf(element, path, col),
    ),
  );
  const actionRegistry = services.set(IActionRegistry, new ActionRegistry());
  actionRegistry.registerActions(actions);
  const keybindings = services.set(
    IKeybindingService,
    new KeybindingService(api, actionRegistry, browserOldBindingStorage()),
  );
  // Your keys are read through a review's server; the Launchpad keeps the defaults.
  if (base) keybindings.loadBindings().catch(() => {});
  return services;
}
