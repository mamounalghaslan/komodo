import { useDockerSelectionState } from "@/lib/hooks";
import { isStopped } from "@/lib/disk";
import { dockerSelectKey } from "@/lib/docker-selection";
import { filterBySplit } from "mogh_ui";
import DeleteStopped from "./delete-stopped";
import { ICONS } from "@/lib/icons";
import { DataTable } from "mogh_ui";
import { containerColumns } from "./container-columns";
import { Section, SectionProps } from "mogh_ui";
import { ShowHideButton } from "mogh_ui";
import { Group } from "@mantine/core";
import { Types } from "komodo_client";
import { SearchInput } from "mogh_ui";

export interface ContainersSectionProps extends SectionProps {
  serverId: string;
  containers: Types.ListContainersResponse;
  show?: boolean;
  setShow?: (show: boolean) => void;
  forceTall?: boolean;
  _search?: [string, (search: string) => void];
  /** Whether stopped containers can be selected, to delete them. */
  selectable?: boolean;
}

export default function ContainersSection({
  serverId,
  containers,
  show = true,
  setShow,
  forceTall,
  _search,
  selectable,
  titleOther,
  ...sectionProps
}: ContainersSectionProps) {
  const filtered = _search
    ? filterBySplit(containers, _search[0], (container) => container.name)
    : containers;
  // The rows shown only (lib/docker-selection.ts), when selectable.
  const stopped = filtered.filter(({ state }) => isStopped(state));
  const selectionState = useDockerSelectionState(
    "Container",
    selectable
      ? stopped.map(({ name }) => dockerSelectKey(serverId, name))
      : undefined,
  );
  const [selection, setSelection] = selectionState;

  return (
    <Section
      titleOther={titleOther}
      title={!titleOther ? "Containers" : undefined}
      icon={!titleOther ? <ICONS.Container size="1.3rem" /> : undefined}
      {...sectionProps}
    >
      {show && (
        <>
          {(selectable || _search || setShow) && (
            <Group justify="space-between">
              <Group>
                {selectable && (
                  <DeleteStopped
                    selected={stopped
                      .filter(
                        ({ name }) =>
                          selection[dockerSelectKey(serverId, name)],
                      )
                      .map(({ id, name }) => ({
                        server_id: serverId,
                        id,
                        name,
                      }))}
                    onStarted={() => setSelection({})}
                  />
                )}
                {_search && (
                  <SearchInput value={_search[0]} onSearch={_search[1]} />
                )}
              </Group>

              {setShow && <ShowHideButton show={show} setShow={setShow} />}
            </Group>
          )}

          <DataTable
            mih={forceTall ? "60vh" : undefined}
            tableKey="server-containers"
            data={filtered}
            selectOptions={
              selectable
                ? {
                    selectKey: ({ name }) => dockerSelectKey(serverId, name),
                    state: selectionState,
                    canSelectRow: (row) => isStopped(row.original.state),
                  }
                : undefined
            }
            columns={containerColumns({ serverId, clientSorted: true })}
          />
        </>
      )}
    </Section>
  );
}
