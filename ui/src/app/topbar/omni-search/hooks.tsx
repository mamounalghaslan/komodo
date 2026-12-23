import { useRead } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { termMatchesTypeKeyword } from "@/lib/utils";
import { containerLink } from "@/lib/links";
import { ResourceComponents } from "@/resources";
import {
  createSpotlight,
  SpotlightActionData,
  SpotlightActionGroupData,
} from "@mantine/spotlight";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { DOCKER_LINK_ICONS } from "@/components/docker/link";
import { Types } from "komodo_client";
import { useDebounce } from "mogh_ui";
import { keepPreviousData } from "@tanstack/react-query";

const ITEM_LIMIT = 7;

// Use a dedicated store to allow selection control below.
export const [spotlightStore, spotlight] = createSpotlight();

export function useOmniSearch(opened: boolean) {
  const navigate = useNavigate();
  const nav = useCallback(
    (to: string) => {
      navigate(to);
      spotlight.close();
    },
    [navigate],
  );

  const [search, setSearch] = useState("");
  const searchTerms = useMemo(
    () =>
      search
        .toLowerCase()
        .split(" ")
        .map((term) => term.trim())
        .filter((term) => term),
    [search],
  );

  const debouncedTerms = useDebounce(searchTerms, 500);

  const containersQuery: Types.ListAllContainers = useMemo(
    () => ({
      terms: debouncedTerms
        // Allows search like 'cont my name' to return containers matching 'my name'
        .filter((term) => !termMatchesTypeKeyword("containers", term)),
      limit: 10,
      page: 0,
    }),
    [debouncedTerms],
  );

  const containers = useRead("ListAllContainers", containersQuery, {
    refetchInterval: 15_000,
    // Only fetch when open and there is query typed
    enabled: opened && !!debouncedTerms.length,
    // Keep the previous results visible while fetching after a search
    // change to prevent resource flashing.
    placeholderData: keepPreviousData,
  }).data;

  const servers = useRead(
    "ListServers",
    {
      query: {
        // Allows search like 'serv my name', as above
        terms: debouncedTerms.filter(
          (term) => !termMatchesTypeKeyword("servers", term),
        ),
      },
      limit: 10,
    },
    {
      refetchInterval: 15_000,
      enabled: opened,
      placeholderData: keepPreviousData,
    },
  ).data;

  const _actions = useMemo(() => {
    return [
      {
        group: "",
        actions: (
          [
            ["Dashboard", ICONS.Dashboard, "/"],
            ["Containers", ICONS.Container, "/containers"],
            ["Images", ICONS.Image, "/images"],
            ["Volumes", ICONS.Volume, "/volumes"],
            ["Cleanup", ICONS.Prune, "/cleanup"],
            ["Alerts", ICONS.Alert, "/alerts"],
            ["Updates", ICONS.Update, "/updates"],
            ["Settings", ICONS.Settings, "/settings"],
          ] as const
        )
          .filter(([label]) =>
            searchTerms.every((term) => label.toLowerCase().includes(term)),
          )
          .map(([label, Icon, to]): SpotlightActionData => ({
            id: label,
            label,
            leftSection: <Icon size="1.3rem" />,
            onClick: () => nav(to),
          })),
      },

      {
        group: "Servers",
        actions:
          servers
            // The rows shown are from the search before while the next
            // one loads.
            ?.filter(({ name }) =>
              searchTerms.every(
                (term) =>
                  name.toLowerCase().includes(term) ||
                  termMatchesTypeKeyword("servers", term),
              ),
            )
            .map(({ id, name }) => ({
              id: "Server " + name,
              label: name,
              onClick: () => nav(`/servers/${id}`),
              leftSection: (
                <ResourceComponents.Server.Icon id={id} size="1.3rem" />
              ),
            })) ?? [],
      },

      {
        group: "Containers",
        actions:
          containers?.map((container) => ({
            id: (container.server_id ?? "") + " " + container.name,
            label: container.name,
            description: "Server: " + container.server_name,
            onClick: () =>
              nav(containerLink(container.server_id ?? "", container.name)),
            leftSection: (
              <DOCKER_LINK_ICONS.Container
                serverId={container.server_id!}
                name={container.name}
                size="1.3rem"
              />
            ),
          })) ?? [],
      },
    ];
  }, [containers, servers, searchTerms, nav]);

  useEffect(() => {
    // Mantine only auto selects the first action when the query changes,
    // but the omni search actions settle later (debounce + fetch),
    // which can leave nothing selected. Select the first action
    // whenever newly settled actions render.
    const { listId } = spotlightStore.getState();
    const list = listId ? document.getElementById(listId) : null;
    if (!list) return;
    list.querySelector("[data-selected]")?.removeAttribute("data-selected");
    const first = list.querySelector("[data-action]");
    if (first) {
      first.setAttribute("data-selected", "true");
      first.scrollIntoView({ block: "nearest" });
    }
    spotlightStore.updateState((state) => ({
      ...state,
      selected: first ? 0 : -1,
    }));
  }, [_actions]);

  // LIMIT the action count for performance.
  let count = 0;
  const actions: SpotlightActionGroupData[] = [];
  for (const group of _actions) {
    const groupActions = [];
    for (const action of group.actions) {
      if (count >= ITEM_LIMIT) {
        break;
      }
      groupActions.push(action);
      count += 1;
    }
    if (groupActions.length) {
      actions.push({ group: group.group, actions: groupActions });
    }
    if (count >= ITEM_LIMIT) {
      break;
    }
  }

  return {
    search,
    setSearch,
    actions,
  };
}
