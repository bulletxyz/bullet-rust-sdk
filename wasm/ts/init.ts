/**
 * Wrap a wasm-bindgen async `init` function so concurrent callers share a single
 * download/instantiation, and rejections clear the cached promise so retries work.
 */
export function createSingleFlightInit<TInput, TOutput>(
  rawInit: (input?: TInput | Promise<TInput>) => Promise<TOutput>,
): (input?: TInput | Promise<TInput>) => Promise<TOutput> {
  let initPromise: Promise<TOutput> | undefined;
  return (input?: TInput | Promise<TInput>): Promise<TOutput> => {
    if (initPromise === undefined) {
      initPromise = rawInit(input).catch((error: unknown) => {
        initPromise = undefined;
        throw error;
      });
    }
    return initPromise;
  };
}
