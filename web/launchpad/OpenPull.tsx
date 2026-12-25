import { useParams } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { api } from "../platform/api";
import { reasonOf } from "../platform/errors";
import { AllReviews, EmptyState } from "../ui/EmptyState";
import { WarningCircle } from "../ui/icons";
import { Spinner } from "../ui/Spinner";

/**
 * A link to a pull request (`nit://github.com/acme/shop/pull/7`): its review opens in this tab,
 * in the folder nit last reviewed its repository in, as the Launchpad's Review does.
 */
export function OpenPull() {
  const { host, owner, repo, number } = useParams({ from: "/$host/$owner/$repo/pull/$number" });
  const name = `${owner}/${repo} #${number}`;
  const [failed, setFailed] = useState<string | null>(null);
  useEffect(() => {
    api.openPull(host, `${owner}/${repo}`, Number(number)).then(
      ({ id }) => location.replace(`/r/${id}/`),
      (error) => setFailed(reasonOf(error)),
    );
  }, [host, owner, repo, number]);
  return failed ? (
    <EmptyState
      icon={<WarningCircle />}
      title={`${name} didn't open`}
      body={failed}
      actions={<AllReviews tone="primary" />}
    />
  ) : (
    <EmptyState
      icon={<Spinner className="size-4" />}
      title={`Opening ${name}`}
      body="In the folder you last reviewed it in."
    />
  );
}
