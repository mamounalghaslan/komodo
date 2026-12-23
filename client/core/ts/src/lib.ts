import {
  fetchJsonWithCredential,
  MoghAuthClient,
  type RequestError,
} from "mogh_auth_client";
import {
  ExecuteResponses,
  ReadResponses,
  WriteResponses,
} from "./responses.js";
import {
  ExecuteRequest,
  ReadRequest,
  Update,
  UpdateListItem,
  UpdateStatus,
  User,
  WriteRequest,
  WsLoginMessage,
} from "./types.js";

export * as MoghAuth from "mogh_auth_client";
export * as Types from "./types.js";
export type {
  ExecuteResponses,
  ReadResponses,
  WriteResponses,
  RequestError,
};

// The client rejects with mogh_auth_client's `RequestError`: its
// `status` is the http status, `1` when Core wasn't reached (network /
// CORS failure, no answer in time, or a redirect, which a request with
// a credential doesn't follow), and `0` when the client gave up
// on its own (eg. polling an Update past the given deadline). `server`
// is set when the error body is Core's own (not a proxy's page, nor an
// auth gateway's `401` / `403` in front of Core).

/** What the client rejects with when it gives up on its own (`status: 0`). */
function clientError(error: string, trace: string[] = []): RequestError {
  return { status: 0, result: { error, trace } };
}

/**
 * How long polling an Update waits for it to complete by default.
 * Longer than executions take: it only keeps a caller from waiting
 * forever on an Update which never completes.
 */
export const DEFAULT_POLL_TIMEOUT_MS = 24 * 60 * 60_000;

/** Options for polling an Update until it is complete. */
export type PollOptions = {
  /**
   * Give up after this many milliseconds, rejecting with a
   * [RequestError] with `status: 0`. The execution keeps running on
   * Core. Default: [DEFAULT_POLL_TIMEOUT_MS] (24 hours), `Infinity`
   * waits as long as it takes.
   */
  timeout_ms?: number;
  /** The wait between two polls, in milliseconds. Default: 1000. */
  interval_ms?: number;
};

/** Each poll gives up on a request after this long, and tries again. */
const POLL_REQUEST_TIMEOUT_MS = 30_000;
/** The longest wait between two polls while they fail. */
const POLL_MAX_BACKOFF_MS = 30_000;
/**
 * How long polls may keep failing (Core restarting, a proxy answering
 * 502, ...) before the poll gives up with the last error.
 */
const POLL_MAX_FAILING_MS = 5 * 60_000;

/**
 * Whether a failed poll is worth trying again: Core wasn't reached or
 * didn't answer in time, is rate limiting, or failed itself (eg. a
 * proxy's 502 while Core restarts). Anything else (a `400` for a bad
 * id, a refused token: `401` / `403`, ...) won't pass by retrying.
 */
function transientFailure(error: unknown) {
  const status = (error as Partial<RequestError> | undefined)?.status;
  return (
    status === 1 ||
    status === 408 ||
    status === 429 ||
    (typeof status === "number" && status >= 500 && status <= 599)
  );
}

/** A rejection with a note added to its trace. */
function withNote(error: unknown, note: string): unknown {
  const e = error as Partial<RequestError> | undefined;
  if (!e?.result || typeof e.result.error !== "string") return error;
  return {
    ...e,
    result: {
      ...e.result,
      trace: [...(Array.isArray(e.result.trace) ? e.result.trace : []), note],
    },
  };
}

/**
 * The status of Core's reply to a failed websocket login, which reads
 * `[<status> <reason>]: <error>`, eg.
 * `[401 Unauthorized]: Invalid user credentials`.
 */
function wsLoginFailureStatus(message: string) {
  const status = /^\[(\d{3})\b/.exec(message)?.[1];
  return status ? Number(status) : undefined;
}

/** Why [subscribe_to_update_websocket] stopped. */
export type UpdateSubscriptionEnd =
  | { type: "Cancelled" }
  /**
   * Core refused the login (eg. `[401 Unauthorized]: ...` for
   * an ended session) or the user (`INVALID_USER`, who can't log in
   * any more): trying again would be refused too.
   */
  | { type: "Refused"; status?: number; message: string }
  /** The socket closed, and `retry` is off. */
  | { type: "Closed" };

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** The credentials of `KomodoClient`: a login token (`auth.login`). */
export type InitOptions = { type: "jwt"; params: { jwt: string } };

export class CancelToken {
  cancelled: boolean;
  constructor() {
    this.cancelled = false;
  }
  cancel() {
    this.cancelled = true;
  }
}

export type ClientState = {
  jwt: string | undefined;
};

/** The update websocket's path, as Core receives it. */
const UPDATE_WS_PATH = "/ws/update";

/**
 * Initialize a new client for Komodo. The url may end with `/`
 * (eg. `https://komodo.example.com/`): it is trimmed, the paths
 * start with one.
 */
export function KomodoClient(url: string, options: InitOptions) {
  url = url.replace(/\/+$/, "");
  const state: ClientState = { jwt: options.params.jwt };

  const auth = MoghAuthClient(url + "/auth", state);

  /**
   * Rejects with a [RequestError]. Sent by mogh_auth_client's
   * `fetchJsonWithCredential`, with the jwt and
   * `credentials: "include"`. It follows no redirect: the jwt or the
   * body would go along to wherever it points.
   */
  const request = async <Params = undefined, Res = unknown>(
    path: "/user" | "/read" | "/execute" | "/write",
    type: string,
    params: Params,
    method = "POST",
    signal?: AbortSignal,
  ): Promise<Res> =>
    await fetchJsonWithCredential<Res>(
      `${url}${path}${type ? "/" + type : ""}`,
      {
        method,
        signal,
        body: JSON.stringify(params),
        headers: { "content-type": "application/json" },
      },
      state,
    );

  const getUser = async () =>
    await request<undefined, User>("/user", "", undefined, "GET");

  const read = async <
    T extends ReadRequest["type"],
    Req extends Extract<ReadRequest, { type: T }>,
  >(
    type: T,
    params: Req["params"],
  ) =>
    await request<Req["params"], ReadResponses[Req["type"]]>(
      "/read",
      type,
      params,
    );

  const write = async <
    T extends WriteRequest["type"],
    Req extends Extract<WriteRequest, { type: T }>,
  >(
    type: T,
    params: Req["params"],
  ) =>
    await request<Req["params"], WriteResponses[Req["type"]]>(
      "/write",
      type,
      params,
    );

  const execute = async <
    T extends ExecuteRequest["type"],
    Req extends Extract<ExecuteRequest, { type: T }>,
  >(
    type: T,
    params: Req["params"],
  ) =>
    await request<Req["params"], ExecuteResponses[Req["type"]]>(
      "/execute",
      type,
      params,
    );

  const execute_and_poll = async <
    T extends ExecuteRequest["type"],
    Req extends Extract<ExecuteRequest, { type: T }>,
  >(
    type: T,
    params: Req["params"],
    options?: PollOptions,
  ) => {
    const res = await execute(type, params);
    return await poll_execution_update(res as any as Update, options);
  };

  /** Follows the Update an execute call answered with until it completes. */
  const poll_execution_update = async (
    update: Update,
    options?: PollOptions,
  ) => {
    if (update.status === UpdateStatus.Complete) return update;
    const id = update._id?.$oid;
    if (!id) {
      // Its `success` says nothing about the execution yet.
      throw clientError(
        `Core answered ${update.operation} with an in progress Update without an id, which can't be followed to completion`,
        ["Its result can be found among the Updates of the target"],
      );
    }
    return await poll_update_until_complete(id, options);
  };

  const poll_update_until_complete = async (
    update_id: string,
    {
      timeout_ms = DEFAULT_POLL_TIMEOUT_MS,
      interval_ms = 1_000,
    }: PollOptions = {},
  ): Promise<Update> => {
    if (!update_id) {
      throw clientError("Can't poll an Update without an id");
    }
    const deadline = Date.now() + timeout_ms;
    let status: UpdateStatus | undefined;
    const timedOut = () =>
      clientError(`Timed out waiting for Update ${update_id} to complete`, [
        `Still ${status ?? "not polled"} after ${timeout_ms}ms, the execution keeps running on Core`,
      ]);
    // Consecutive failed polls, and since when.
    let failures = 0;
    let failingSince: number | undefined;
    while (true) {
      const wait = failures
        ? Math.min(interval_ms * 2 ** failures, POLL_MAX_BACKOFF_MS)
        : interval_ms;
      const untilDeadline = deadline - Date.now();
      if (untilDeadline <= 0) throw timedOut();
      await sleep(Math.min(wait, untilDeadline));
      // Each request gets a timeout of its own, a stalled connection
      // would otherwise hang the poll. The last one before the
      // deadline still gets a second.
      const requestTimeout = Math.min(
        POLL_REQUEST_TIMEOUT_MS,
        Math.max(deadline - Date.now(), 1_000),
      );
      try {
        const update = await request<{ id: string }, Update>(
          "/read",
          "GetUpdate",
          { id: update_id },
          "POST",
          AbortSignal.timeout(requestTimeout),
        );
        failures = 0;
        failingSince = undefined;
        status = update.status;
        if (update.status === UpdateStatus.Complete) {
          return update;
        }
      } catch (error) {
        if (!transientFailure(error)) throw error;
        failures += 1;
        failingSince ??= Date.now();
        if (Date.now() - failingSince > POLL_MAX_FAILING_MS) {
          throw withNote(
            error,
            `Stopped polling Update ${update_id} after failing for ${POLL_MAX_FAILING_MS / 60_000} minutes, the execution may still be running`,
          );
        }
      }
      if (Date.now() >= deadline) {
        throw timedOut();
      }
    }
  };

  const core_version = () => read("GetVersion", {}).then((res) => res.version);

  type UpdateWebsocketHandlers = {
    on_update: (update: UpdateListItem) => void;
    on_login?: () => void;
    on_open?: () => void;
    on_close?: () => void;
    /** The login is refused, or no longer valid. */
    on_invalid_user?: (msg: any) => void;
  };

  const get_update_websocket = (handlers: UpdateWebsocketHandlers) =>
    connect_update_websocket(handlers);

  /**
   * [get_update_websocket], also telling when Core refused the
   * credentials (a `[401 Unauthorized]: ...` / `[403 Forbidden]: ...`
   * login reply) or the user (`INVALID_USER`), rather than failing
   * the login otherwise (eg. `[429 Too Many Requests]: ...`).
   */
  const connect_update_websocket = ({
    on_update,
    on_login,
    on_open,
    on_close,
    on_invalid_user,
    on_refused,
  }: UpdateWebsocketHandlers & {
    on_refused?: (status: number | undefined, message: string) => void;
  }) => {
    const ws = new WebSocket(url.replace("http", "ws") + UPDATE_WS_PATH);

    // Handle login on websocket open
    ws.addEventListener("open", () => {
      on_open?.();
      const login_msg: WsLoginMessage = {
        type: "Jwt",
        params: { jwt: options.params.jwt },
      };
      ws.send(JSON.stringify(login_msg));
    });

    ws.addEventListener("message", ({ data }: MessageEvent) => {
      if (data == "LOGGED_IN") return on_login?.();
      let message: any;
      try {
        message = JSON.parse(data);
      } catch {
        // eg. the "[401 Unauthorized]: ..." login failure text
        const status = wsLoginFailureStatus(String(data));
        if (status === 401 || status === 403) {
          on_refused?.(status, String(data));
        }
        return on_invalid_user?.(String(data));
      }
      // Control frame sent by Core before it closes the socket
      // when the login is no longer valid.
      if (message?.type === "INVALID_USER") {
        on_refused?.(undefined, String(message.msg ?? "INVALID_USER"));
        return on_invalid_user?.(message.msg);
      }
      if (!message?.target || !message?.operation) return;
      on_update(message);
    });

    if (on_close) {
      ws.addEventListener("close", on_close);
    }

    return ws;
  };

  const subscribe_to_update_websocket = async ({
    on_update,
    on_open,
    on_login,
    on_close,
    on_invalid_user,
    retry = true,
    retry_timeout_ms = 5_000,
    cancel = new CancelToken(),
    on_cancel,
  }: {
    on_update: (update: UpdateListItem) => void;
    on_login?: () => void;
    on_open?: () => void;
    on_close?: () => void;
    /**
     * Core refused the login, or it is no longer valid. Also called for
     * a login which failed otherwise (eg. `[429 Too Many Requests]: ...`),
     * which is retried.
     */
    on_invalid_user?: (msg: any) => void;
    retry?: boolean;
    retry_timeout_ms?: number;
    cancel?: CancelToken;
    on_cancel?: () => void;
  }): Promise<UpdateSubscriptionEnd> => {
    while (true) {
      if (cancel.cancelled) {
        on_cancel?.();
        return { type: "Cancelled" };
      }

      // Whether Core refused the credentials (`[401 Unauthorized]`
      // / `[403 Forbidden]`) or the user (`INVALID_USER`). Logging
      // in again would be refused too, and each refusal counts
      // against Core's per IP auth rate limit, which every client
      // on this IP shares.
      let refused: { status?: number; message: string } | undefined;
      // Rejects for a url the runtime won't make a socket for: no try
      // could succeed. Core being down shows as the socket closing,
      // which is retried below.
      const ws = connect_update_websocket({
        on_open,
        on_login,
        on_update,
        on_close,
        on_invalid_user,
        on_refused: (status, message) => {
          refused = { status, message };
        },
      });

      try {
        // The close event comes after every message Core sent before
        // closing (eg. `INVALID_USER`), unlike the `readyState` change.
        let closed = false;
        ws.addEventListener("close", () => {
          closed = true;
        });

        // This while loop will end when the socket is closed
        while (!closed) {
          if (cancel.cancelled) ws.close();
          // Sleep for a bit before checking for websocket closed
          await new Promise((resolve) => setTimeout(resolve, 500));
        }

        if (cancel.cancelled) {
          // Handled above, without waiting to retry first.
          continue;
        }

        if (refused) {
          return { type: "Refused", ...refused };
        }

        if (retry) {
          // Sleep for a bit before retrying connection to avoid spam.
          await new Promise((resolve) => setTimeout(resolve, retry_timeout_ms));
        } else {
          return { type: "Closed" };
        }
      } catch (error) {
        console.error(error);
        if (retry) {
          // Sleep for a bit before retrying (eg. a handler threw).
          await new Promise((resolve) => setTimeout(resolve, retry_timeout_ms));
        } else {
          return { type: "Closed" };
        }
      }
    }
  };

  return {
    /**
     * Call the `/auth` api.
     *
     * ```
     * const { jwt } = await komodo.auth.login("LoginLocalUser", {
     *   username: "test-user",
     *   password: "test-pass"
     * });
     * ```
     *
     * https://docs.rs/mogh_auth_client/latest/mogh_auth_client/api/index.html
     */
    auth,
    /**
     * Get the current (calling) user.
     *
     * ```
     * const user = await komodo.getUser();
     * ```
     *
     * https://docs.rs/komodo_client/latest/komodo_client/entities/user/struct.User.html
     */
    getUser,
    /**
     * Call the `/read` api.
     *
     * ```
     * const server = await komodo.read("GetServer", {
     *   server: "my-server"
     * });
     * ```
     *
     * https://docs.rs/komodo_client/latest/komodo_client/api/read/index.html
     */
    read,
    /**
     * Call the `/write` api.
     *
     * ```
     * const server = await komodo.write("UpdateServer", {
     *   id: "my-server",
     *   config: {
     *     enabled: true
     *   }
     * });
     * ```
     *
     * https://docs.rs/komodo_client/latest/komodo_client/api/write/index.html
     */
    write,
    /**
     * Call the `/execute` api.
     *
     * ```
     * const update = await komodo.execute("TestAlerter", {
     *   alerter: "my-alerter"
     * });
     * ```
     *
     * NOTE. These calls return immediately when the update is created, NOT when the execution task finishes.
     * To have the call only return when the task finishes, use [execute_and_poll].
     *
     * https://docs.rs/komodo_client/latest/komodo_client/api/execute/index.html
     */
    execute,
    /**
     * Call the `/execute` api, and poll the update until the task has completed.
     *
     * ```
     * const update = await komodo.execute_and_poll("TestAlerter", {
     *   alerter: "my-alerter"
     * });
     * ```
     *
     * Polls like [poll_update_until_complete], which takes the same `options`.
     * Rejects when the Update can't be followed (Core answered without its id).
     *
     * https://docs.rs/komodo_client/latest/komodo_client/api/execute/index.html
     */
    execute_and_poll,
    /**
     * Poll an Update (returned by the `execute` calls) until the `status` is `Complete`.
     * https://docs.rs/komodo_client/latest/komodo_client/entities/update/struct.Update.html#structfield.status.
     *
     * Polls failing for a while (Core restarting, a proxy's `502`, a `429`) are retried with
     * backoff, for up to 5 minutes in a row. Other failures reject at once. Gives up after
     * `timeout_ms` (default 24 hours), rejecting with a [RequestError] with `status: 0`.
     *
     * ```
     * const update = await komodo.poll_update_until_complete(id, { timeout_ms: 600_000 });
     * ```
     */
    poll_update_until_complete,
    /** Returns the version of Komodo Core the client is calling to. */
    core_version,
    /**
     * Connects to update websocket, performs login and attaches handlers,
     * and returns the WebSocket handle.
     */
    get_update_websocket,
    /**
     * Subscribes to the update websocket with automatic reconnect loop.
     *
     * Note. Awaiting this method only finishes once cancelled, or once
     * Core refuses the login (bad credentials, `[401 Unauthorized]` /
     * `[403 Forbidden]`) or the user (who can't log in any more,
     * `INVALID_USER`), after calling `on_invalid_user`: logging in
     * again would only be refused again, and count against Core's auth
     * rate limit. It resolves with the reason ([UpdateSubscriptionEnd]),
     * the refusal included.
     *
     * It rejects at once for a url the `WebSocket` refuses.
     */
    subscribe_to_update_websocket,
  };
}
