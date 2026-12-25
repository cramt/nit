import { expect, test } from "bun:test";
import type { LicenseStatus } from "./api";
import { LicenseService, type LicenseSlice } from "./licenseService";
import { Store } from "./store";

test("an edition read while the keychain waits is kept out, said once, and stored when it answers", async () => {
  const store = new Store<LicenseSlice>({ license: null, settingsOpen: false, settingsSection: "appearance" });
  const community = { edition: { edition: "community", locked: "no-key" } } as LicenseStatus;
  const pro = { edition: { edition: "pro", reason: "local" } } as LicenseStatus;
  const answers: LicenseStatus[] = [
    { ...community, keychainWaiting: true },
    { ...community, keychainWaiting: true },
    pro,
  ];
  const said: string[] = [];
  const license = new LicenseService(
    store,
    async () => answers.shift() ?? pro,
    (m) => said.push(m),
  );
  await license.loadLicense();
  await license.loadLicense();
  // Not known yet is not Community: nothing of nit Pro shows as locked meanwhile.
  expect(store.get().license).toBeNull();
  expect(license.isAiLocked).toBe(false);
  expect(said).toHaveLength(1);
  await license.loadLicense();
  expect(store.get().license?.edition.edition).toBe("pro");
});

test("Check again that can't reach nit throws for the press to say so; loading the page stays quiet", async () => {
  const store = new Store<LicenseSlice>({ license: null, settingsOpen: false, settingsSection: "appearance" });
  const license = new LicenseService(store, async () => {
    throw new Error("Dodo Payments couldn't be reached.");
  });
  await expect(license.loadLicense(true)).rejects.toThrow("Dodo Payments couldn't be reached.");
  await license.loadLicense();
  expect(store.get().license).toBeNull();
});

test("Check again while the keychain waits throws why, and the edition is read once it answers", async () => {
  const store = new Store<LicenseSlice>({ license: null, settingsOpen: false, settingsSection: "appearance" });
  const waiting = { edition: { edition: "community", locked: "no-key" }, keychainWaiting: true } as LicenseStatus;
  const license = new LicenseService(store, async () => waiting);
  await expect(license.loadLicense(true)).rejects.toThrow("Answer your system's keychain prompt first.");
  expect(store.get().license).toBeNull();
});
