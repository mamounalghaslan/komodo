import { Types } from "komodo_client";
import { ResourceComponents, UsableResource } from ".";
import { Button, ButtonProps, Combobox, Group, Text } from "@mantine/core";
import { fmtResourceType } from "@/lib/formatting";
import { useDebounce, useSearchCombobox } from "mogh_ui";
import { SearchPicker, pickerTargetProps } from "mogh_ui";
import { keepPreviousData } from "@tanstack/react-query";
import { useEffect, useMemo } from "react";
import { useRead } from "@/lib/hooks";

export interface ResourceSelectorProps {
  type: UsableResource;
  selected: string | undefined;
  onSelect?: (id: string) => void;
  targetProps?: ButtonProps;
}

/** The rows the picker shows, at most. */
const SELECTOR_LIMIT = 10;

export default function ResourceSelector({
  type,
  selected,
  onSelect,
  targetProps,
}: ResourceSelectorProps) {
  const picker = useSearchCombobox();
  const { combobox } = picker;
  // Searched by Core (the query's terms), not in the browser.
  const debouncedSearch = useDebounce(picker.search, 200);
  const terms = useMemo(
    () =>
      debouncedSearch
        .split(" ")
        .map((item) => item.trim())
        .filter((item) => !!item),
    [debouncedSearch],
  );

  const Components = ResourceComponents[type];
  const selectedResource = Components.useListItem(selected);

  const { data: __resources } = useRead(
    `List${type}s`,
    {
      query: { templates: Types.TemplatesQueryBehavior.Exclude, terms },
      limit: SELECTOR_LIMIT,
    },
    // Keep the previous options visible while the
    // next search fetches, to prevent flashing.
    { placeholderData: keepPreviousData },
  );

  const resources = useMemo(
    (): Types.ResourceListItem<unknown>[] => [...(__resources ?? [])],
    [__resources],
  );

  useEffect(() => {
    // useSearchCombobox only selects the first option when the search
    // input changes, but the options settle later (debounce + fetch),
    // which can leave nothing selected. Select the first option
    // whenever newly settled options render.
    combobox.selectFirstOption();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- combobox (Mantine's useCombobox) is a new object every render, depending on it would reset the highlighted option on every render
  }, [resources]);

  const name = selectedResource?.name;

  if (
    terms.length === 0 &&
    selectedResource &&
    resources.every((resource) => resource.id !== selectedResource.id)
  ) {
    resources.push(selectedResource);
  }

  return (
    <SearchPicker
      picker={picker}
      onOptionSubmit={(id) => {
        onSelect?.(id);
        combobox.closeDropdown();
      }}
      onClear={() => onSelect?.("")}
      canClear={!!selected}
      clearLabel={`Clear the ${fmtResourceType(type)}`}
      empty={resources.length === 0}
      searchPlaceholder="search..."
      target={
        <Button
          w="fit-content"
          maw="100%"
          {...pickerTargetProps(combobox)}
          loading={!resources}
          {...targetProps}
        >
          <Group gap="xs" wrap="nowrap">
            <Components.Icon id={selected} />
            <Text className="text-ellipsis">
              {name || `Select ${fmtResourceType(type)}`}
            </Text>
          </Group>
        </Button>
      }
    >
      {resources.map((resource) => (
        <Combobox.Option key={resource.id} value={resource.id}>
          <Group gap="xs">
            <Components.Icon id={resource.id} />
            <Text>{resource.name}</Text>
          </Group>
        </Combobox.Option>
      ))}
    </SearchPicker>
  );
}
