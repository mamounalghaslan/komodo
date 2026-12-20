import { ICONS } from "@/lib/icons";
import { usagePercent } from "@/lib/stats";
import { Stack } from "@mantine/core";
import { Types } from "komodo_client";
import { StatBar } from "mogh_ui";

/**
 * The usage and memory of the Server's GPUs: averaged / combined when
 * there are several (each is listed in the GPUs table). Nothing
 * without a GPU. No thresholds: a busy GPU is a GPU in use.
 */
export default function ServerGpuUsage({
  stats,
}: {
  stats: Types.SystemStats | undefined;
}) {
  const gpus = stats?.gpus ?? [];
  if (gpus.length === 0) return null;
  const usage =
    gpus.reduce((acc, gpu) => acc + gpu.usage_perc, 0) / gpus.length;
  const memUsed = gpus.reduce((acc, gpu) => acc + gpu.mem_used_gb, 0);
  const memTotal = gpus.reduce((acc, gpu) => acc + gpu.mem_total_gb, 0);
  return (
    <Stack w={{ base: "100%", lg: "auto" }}>
      <StatBar
        title="GPU Usage"
        icon={<ICONS.Gpu size="1.3rem" />}
        description={
          gpus.length === 1 ? (
            gpus[0].name
          ) : (
            <>
              Average across <b>{gpus.length}</b> GPUs
            </>
          )
        }
        percentage={usage}
        warning={undefined}
        critical={undefined}
        flex="1"
      />
      <StatBar
        title="GPU Memory"
        icon={<ICONS.Gpu size="1.3rem" />}
        description={
          memTotal > 0 && (
            <>
              <b>{memUsed.toFixed(1)} GB</b> of <b>{memTotal.toFixed(1)} GB</b>{" "}
              in use
            </>
          )
        }
        percentage={usagePercent(memUsed, memTotal)}
        warning={undefined}
        critical={undefined}
        flex="1"
      />
    </Stack>
  );
}
