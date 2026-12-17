import createClient from "openapi-fetch";
import type { components, paths } from "./schema";

export type Schemas = components["schemas"];
export type ProductCard = Schemas["ProductCard"];
export type ProductDetail = Schemas["ProductDetail"];
export type Home = Schemas["Home"];
export type Problem = Schemas["Problem"];

/** problem+json 오류를 그대로 들고 다니는 예외 */
export class ApiError extends Error {
  constructor(
    public readonly status: number,
    public readonly problem: Partial<Problem>,
  ) {
    super(problem.detail ?? problem.title ?? `HTTP ${status}`);
  }
}

export type ApiClient = ReturnType<typeof createApiClient>;

/** 웹은 같은 출처(`""`, Vite 프록시), 앱은 EXPO_PUBLIC_API_URL */
export function createApiClient(baseUrl: string) {
  return createClient<paths>({ baseUrl });
}

/** openapi-fetch 응답을 값 또는 ApiError로 */
export async function unwrap<T>(p: Promise<{ data?: T; error?: unknown; response: Response }>): Promise<T> {
  const { data, error, response } = await p;
  if (error !== undefined || data === undefined) {
    throw new ApiError(response.status, (error ?? {}) as Partial<Problem>);
  }
  return data;
}
