import { ICONS } from "@/lib/icons";
import { resourceTypeParam } from "@/lib/targets";
import ResourceSelector from "@/resources/selector";
import { ActionIcon, Group, Pagination, Select } from "@mantine/core";
import { fmtOperation } from "@/lib/formatting";
import { ReactNode } from "react";
import { SetURLSearchParams } from "react-router-dom";

export interface TargetFilterBarProps {
  /** The page's url search params, which hold the filters. */
  params: URLSearchParams;
  setParams: SetURLSearchParams;
  /** The url key of the third filter (eg. `operation`). */
  valueKey: string;
  valuePlaceholder: string;
  /** Its values for the picked server (all without one). */
  values: string[];
  /** More filters, before the reset button. */
  children?: ReactNode;
  page: number;
  setPage: (page: number) => void;
  hasNextPage: boolean;
}

/**
 * The filters of the Updates page: a server, a value whose choices
 * follow it (the operation) and reset, all kept in the url, and the
 * pagination. Only servers have a page of their own to filter by.
 */
export default function TargetFilterBar({
  params,
  setParams,
  valueKey,
  valuePlaceholder,
  values,
  children,
  page,
  setPage,
  hasNextPage,
}: TargetFilterBarProps) {
  const type = resourceTypeParam(params) ?? null;
  const id = params.get("id");
  const value = params.get(valueKey);
  const update = (change: (params: URLSearchParams) => void) => {
    const next = new URLSearchParams(params.toString());
    change(next);
    setParams(next);
  };
  return (
    <Group>
      {/* SERVER */}
      <ResourceSelector
        type="Server"
        selected={id ?? undefined}
        onSelect={(id) =>
          update((p) => {
            if (id) {
              p.set("type", "Server");
              p.set("id", id);
            } else {
              p.delete("type");
              p.delete("id");
            }
            // Its choices depend on whether there is a server.
            if (!type || !id) p.delete(valueKey);
          })
        }
        targetProps={{ w: { base: "100%", xs: 250 } }}
      />

      {/* VALUE */}
      <Select
        value={value}
        placeholder={valuePlaceholder}
        onChange={(value) =>
          update((p) => (value ? p.set(valueKey, value) : p.delete(valueKey)))
        }
        data={values.map((value) => ({
          value,
          label: fmtOperation(value),
        }))}
        w={{ base: "100%", xs: 250 }}
        searchable
        clearable
      />

      {children}

      {/* RESET */}
      <ActionIcon
        onClick={() => setParams({})}
        variant="filled"
        color="red"
        disabled={!params.size}
        aria-label="Reset filters"
      >
        <ICONS.Clear size="1rem" />
      </ActionIcon>

      {/* PAGINATION */}
      <Pagination.Root
        total={hasNextPage ? page + 2 : page + 1}
        value={page + 1}
        onChange={(page) => setPage(page - 1)}
      >
        <Group gap="0.2rem" justify="center">
          <Pagination.First />
          <Pagination.Previous />
          <Pagination.Items />
          <Pagination.Next />
        </Group>
      </Pagination.Root>
    </Group>
  );
}
