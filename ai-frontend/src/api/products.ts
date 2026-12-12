import { http } from "@/api/base";

/**
 * Product Membership & Lifecycle —— 前端适配层（P4-ORG Phase 3 +
 * TEAM-COLLAB Greenfield，2026-12-09）。
 *
 * 后端契约（apps/pm-api/src/products.rs）：
 * Team Member 是普通读写协作边界（任意有效 Team Member 可创建 Product，创建者
 * 即首位 Owner；读面 Team-wide）；Product Member/Owner 保留责任与生命周期语义
 * （Owner 生命周期转换、Team Owner 恢复性任命）；Link 建立/解除 = owning Team
 * 任意有效成员（双端同 Team、同租户），abandoned 拦截。
 *
 * 稳定错误 code/message：team_member_required / team_owner_required /
 * product_owner_required / last_owner / already_product_member / already_owner /
 * product_member_not_found / product_abandoned / link_already_exists /
 * product_lifecycle_noop。
 */

/* --------------------------------- 类型 ----------------------------------- */

/** 生命周期（0044 四值化）：normal/suspended/resuming/archived */
export type ProductLifecycleStatus =
  | "normal"
  | "suspended"
  | "resuming"
  | "archived";

export interface ProductProfile {
  id: string;
  team_id: string;
  /** 稳定业务标识（PA-07 §4.8）：全局唯一、创建时自动生成、不可变；引用用 key，关联走 id */
  key: string;
  name: string;
  description: string | null;
  /** PA07-IMP-004 四值化生命周期门禁：suspended/archived 阻塞受影响开发工作 */
  status: ProductLifecycleStatus;
  updated_at: string;
}

export interface ProductMember {
  principal_id: string;
  display_name: string;
  role: "owner" | "member";
  is_active: boolean;
  created_at: string;
}

export interface ProductLink {
  id: string;
  product_id: string;
  project_id: string;
  created_at: string;
}

/* ------------------------------- Team 面（创建/列表） ---------------------- */

export interface CreateProductBody {
  name: string;
  description?: string;
}

/** POST /v1/pm/teams/{team_id}/products（任意有效 Team Member；创建者即首位 Owner） */
export async function createProduct(
  teamId: string,
  body: CreateProductBody
): Promise<ProductProfile> {
  return http.post<ProductProfile>(`/v1/pm/teams/${teamId}/products`, body);
}

/**
 * GET /v1/pm/teams/{team_id}/products —— owning Team 全量（TEAM-COLLAB：
 * Team-wide 列表发现，Membership 不再是门槛）。
 */
export async function listProducts(teamId: string): Promise<ProductProfile[]> {
  const res = await http.get<{ items: ProductProfile[] }>(
    `/v1/pm/teams/${teamId}/products`
  );
  return res.items ?? [];
}

/* ------------------------------- Product 面 -------------------------------- */

/** GET /v1/pm/products/{id}（owning Team 有效成员可读） */
export async function fetchProduct(productId: string): Promise<ProductProfile> {
  return http.get<ProductProfile>(`/v1/pm/products/${productId}`);
}

export async function listProductMembers(
  productId: string
): Promise<ProductMember[]> {
  const res = await http.get<{ items: ProductMember[] }>(
    `/v1/pm/products/${productId}/members`
  );
  return res.items ?? [];
}

/** POST /v1/pm/products/{id}/members（所有 Product Member 平权；role 恒 member） */
export async function addProductMember(
  productId: string,
  principalId: string
): Promise<void> {
  await http.post(`/v1/pm/products/${productId}/members`, {
    principal_id: principalId
  });
}

/** DELETE /v1/pm/products/{id}/members/{pid}（移除普通成员；末位 Owner 服务端拒绝） */
export async function removeProductMember(
  productId: string,
  principalId: string
): Promise<void> {
  await http.delete(`/v1/pm/products/${productId}/members/${principalId}`);
}

/** POST .../members/{pid}/appoint-owner（任一 Product Owner：继任指定，多 Owner 并存） */
export async function appointProductOwner(
  productId: string,
  principalId: string
): Promise<void> {
  await http.post(
    `/v1/pm/products/${productId}/members/${principalId}/appoint-owner`,
    {}
  );
}

/** POST .../members/{pid}/demote-owner（第一轮仅 Team Owner） */
export async function demoteProductOwner(
  productId: string,
  principalId: string
): Promise<void> {
  await http.post(
    `/v1/pm/products/${productId}/members/${principalId}/demote-owner`,
    {}
  );
}

/**
 * POST /v1/pm/products/{id}/lifecycle（任意 Product Owner）。
 * PA07-IMP-004 四动作：abandon→archived / suspend→suspended / resume→resuming
 * / restart|complete_resume→normal；noop 同态 409 product_lifecycle_noop。
 */
export type ProductLifecycleAction =
  | "abandon"
  | "suspend"
  | "resume"
  | "restart"
  | "complete_resume";

export async function setProductLifecycle(
  productId: string,
  action: ProductLifecycleAction
): Promise<ProductProfile> {
  return http.post<ProductProfile>(`/v1/pm/products/${productId}/lifecycle`, {
    action
  });
}

/* ------------------------- PA-07 项目级产品读面（179:3603 E 系列） ---------- */

/** 项目关联产品行：link 有效行 + 产品 profile + 本项目内关联任务计数 */
export interface ProjectProduct {
  link_id: string;
  linked_at: string;
  product: ProductProfile;
  task_count: number;
}

/** GET /v1/pm/projects/{project_id}/products（项目可见：Team 口径按通道分流） */
export async function listProjectProducts(
  projectId: string
): Promise<ProjectProduct[]> {
  const res = await http.get<{ items: ProjectProduct[] }>(
    `/v1/pm/projects/${projectId}/products`
  );
  return res.items ?? [];
}

/** 产品关联任务行（E 页 Tasks tab / Impact Summary；行含调度原料） */
export interface ProductTask {
  id: string;
  code: string;
  project_id: string;
  title: string;
  status: string;
  priority: string;
  planned_end_at: string | null;
  deps_total: number;
  deps_met: number;
  created_at: string;
}

/** GET /v1/pm/products/{id}/tasks（owning Team 有效成员可读） */
export async function listProductTasks(
  productId: string
): Promise<ProductTask[]> {
  const res = await http.get<{ items: ProductTask[] }>(
    `/v1/pm/products/${productId}/tasks`
  );
  return res.items ?? [];
}

/* ---------------------------------- Link ---------------------------------- */

export async function listProductLinks(
  productId: string
): Promise<ProductLink[]> {
  const res = await http.get<{ items: ProductLink[] }>(
    `/v1/pm/products/${productId}/links`
  );
  return res.items ?? [];
}

export async function createProductLink(
  productId: string,
  projectId: string
): Promise<{ id: string }> {
  return http.post<{ id: string }>(`/v1/pm/products/${productId}/links`, {
    project_id: projectId
  });
}

export async function endProductLink(linkId: string): Promise<void> {
  await http.post(`/v1/pm/product-links/${linkId}/end`, {});
}
