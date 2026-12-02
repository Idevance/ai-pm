import type { LoginResult } from "./client";
import { iam } from "./iam";

export interface LoginRequest {
  username: string;
  password: string;
}

export interface SetupStatus {
  setup_required: boolean;
}

/** 菜单树（来自 DB /v1/iam/menus） */
export interface IamMenu {
  id: string;
  parent_id?: string;
  name: string;
  code: string;
  path: string;
  component?: string;
  icon?: string;
  sort_order: number;
  visible: boolean;
  status: string;
  permission_id?: string;
  children: IamMenu[];
}

export interface IamMenuListResponse {
  items: IamMenu[];
  total: number;
}

/** 登录 —— lmms iam-service（经 iam-services SDK，走 /gw → api-gateway） */
export function login(data: LoginRequest): Promise<LoginResult> {
  return iam.auth.login(data);
}

export function logout() {
  return iam.auth.logout();
}

export function getSetupStatus(): Promise<SetupStatus> {
  return iam.auth.setupStatus();
}

export { http, translateError } from "./client";
export type { LoginResult } from "./client";
