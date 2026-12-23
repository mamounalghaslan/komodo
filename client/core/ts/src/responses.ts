import * as Types from "./types.js";

export type ReadResponses = {
  GetVersion: Types.GetVersionResponse;
  GetCoreInfo: Types.GetCoreInfoResponse;
  ListSecrets: Types.ListSecretsResponse;

  // ==== SERVER ====
  GetServersSummary: Types.GetServersSummaryResponse;
  GetServer: Types.GetServerResponse;
  GetServerState: Types.GetServerStateResponse;
  GetPeripheryInformation: Types.GetPeripheryInformationResponse;
  GetServerActionState: Types.GetServerActionStateResponse;
  ListServers: Types.ListServersResponse;
  ListFullServers: Types.ListFullServersResponse;

  // ==== TERMINAL ====
  ListTerminals: Types.ListTerminalsResponse;

  // ==== DOCKER ====
  GetContainersSummary: Types.GetContainersSummaryResponse;
  ListAllContainers: Types.ListAllContainersResponse;
  ListContainers: Types.ListContainersResponse;
  InspectContainer: Types.InspectContainerResponse;
  GetContainerLog: Types.GetContainerLogResponse;
  SearchContainerLog: Types.SearchContainerLogResponse;
  ListComposeProjects: Types.ListComposeProjectsResponse;
  ListNetworks: Types.ListNetworksResponse;
  InspectNetwork: Types.InspectNetworkResponse;
  ListImages: Types.ListImagesResponse;
  ListAllImages: Types.ListAllImagesResponse;
  InspectImage: Types.InspectImageResponse;
  ListImageHistory: Types.ListImageHistoryResponse;
  ListVolumes: Types.ListVolumesResponse;
  ListAllVolumes: Types.ListAllVolumesResponse;
  InspectVolume: Types.InspectVolumeResponse;

  // ==== SERVER STATS ====
  GetSystemInformation: Types.GetSystemInformationResponse;
  GetSystemStats: Types.GetSystemStatsResponse;
  GetHistoricalServerStats: Types.GetHistoricalServerStatsResponse;
  ListSystemProcesses: Types.ListSystemProcessesResponse;

  // ==== ALERTER ====
  GetAlertersSummary: Types.GetAlertersSummaryResponse;
  GetAlerter: Types.GetAlerterResponse;
  ListAlerters: Types.ListAlertersResponse;
  ListFullAlerters: Types.ListFullAlertersResponse;

  // ==== TAG ====
  GetTag: Types.GetTagResponse;
  ListTags: Types.ListTagsResponse;

  // ==== USER ====
  GetUsername: Types.GetUsernameResponse;
  GetPermission: Types.GetPermissionResponse;
  FindUser: Types.FindUserResponse;
  ListUsers: Types.ListUsersResponse;
  ListApiKeys: Types.ListApiKeysResponse;
  ListApiKeysForServiceUser: Types.ListApiKeysForServiceUserResponse;
  ListSigningKeys: Types.ListSigningKeysResponse;
  ListSigningKeysForServiceUser: Types.ListSigningKeysForServiceUserResponse;
  ListLoginRecords: Types.ListLoginRecordsResponse;
  ListPermissions: Types.ListPermissionsResponse;
  ListUserTargetPermissions: Types.ListUserTargetPermissionsResponse;

  // ==== USER GROUP ====
  GetUserGroup: Types.GetUserGroupResponse;
  ListUserGroups: Types.ListUserGroupsResponse;

  // ==== UPDATE ====
  GetUpdate: Types.GetUpdateResponse;
  ListUpdates: Types.ListUpdatesResponse;

  // ==== ALERT ====
  ListAlerts: Types.ListAlertsResponse;
  GetAlert: Types.GetAlertResponse;

  // ==== DISK ====
  ListLatestDiskScans: Types.ListLatestDiskScansResponse;
  ListDiskScanSummaries: Types.ListDiskScanSummariesResponse;
  ListDiskScanHistory: Types.ListDiskScanHistoryResponse;

  // ==== SETTINGS ====
  GetMonitorSettings: Types.GetMonitorSettingsResponse;
  ListJobs: Types.ListJobsResponse;

  // ==== VARIABLE ====
  GetVariable: Types.GetVariableResponse;
  ListVariables: Types.ListVariablesResponse;

  // ==== ONBOARDING KEY ====
  ListOnboardingKeys: Types.ListOnboardingKeysResponse;
};

export type WriteResponses = {
  // ==== RESOURCE ====
  UpdateResourceMeta: Types.UpdateResourceMetaResponse;

  // ==== SERVER ====
  CreateServer: Types.Server;
  CopyServer: Types.Server;
  DeleteServer: Types.Server;
  UpdateServer: Types.Server;
  RenameServer: Types.Update;
  CreateNetwork: Types.Update;
  UpdateServerPublicKey: Types.Update;
  RotateServerKeys: Types.Update;

  // ==== TERMINAL ====
  CreateTerminal: Types.Terminal;
  DeleteTerminal: Types.NoData;
  DeleteAllTerminals: Types.NoData;
  BatchDeleteAllTerminals: Types.NoData;

  // ==== ALERTER ====
  CreateAlerter: Types.Alerter;
  CopyAlerter: Types.Alerter;
  DeleteAlerter: Types.Alerter;
  UpdateAlerter: Types.Alerter;
  RenameAlerter: Types.Update;

  // ==== ONBOARDING KEY ====
  CreateOnboardingKey: Types.CreateOnboardingKeyResponse;
  UpdateOnboardingKey: Types.UpdateOnboardingKeyResponse;
  DeleteOnboardingKey: Types.DeleteOnboardingKeyResponse;

  // ==== USER ====
  PushRecentlyViewed: Types.PushRecentlyViewedResponse;
  SetLastSeenUpdate: Types.SetLastSeenUpdateResponse;
  CreateLocalUser: Types.CreateLocalUserResponse;
  EndUserSessions: Types.EndUserSessionsResponse;
  DeleteUser: Types.DeleteUserResponse;

  // ==== SERVICE USER ====
  CreateServiceUser: Types.CreateServiceUserResponse;
  UpdateServiceUserDescription: Types.UpdateServiceUserDescriptionResponse;
  CreateApiKeyForServiceUser: Types.CreateApiKeyForServiceUserResponse;
  DeleteApiKeyForServiceUser: Types.DeleteApiKeyForServiceUserResponse;
  CreateSigningKeyForServiceUser: Types.CreateSigningKeyForServiceUserResponse;
  DeleteSigningKeyForServiceUser: Types.DeleteSigningKeyForServiceUserResponse;
  UpdateApiKey: Types.UpdateApiKeyResponse;
  UpdateSigningKey: Types.UpdateSigningKeyResponse;

  // ==== USER GROUP ====
  CreateUserGroup: Types.UserGroup;
  RenameUserGroup: Types.UserGroup;
  DeleteUserGroup: Types.UserGroup;
  AddUserToUserGroup: Types.UserGroup;
  RemoveUserFromUserGroup: Types.UserGroup;
  SetUsersInUserGroup: Types.UserGroup;
  SetEveryoneUserGroup: Types.UserGroup;

  // ==== PERMISSIONS ====
  UpdateUserAdmin: Types.UpdateUserAdminResponse;
  UpdateUserBasePermissions: Types.UpdateUserBasePermissionsResponse;
  UpdatePermissionOnResourceType: Types.UpdatePermissionOnResourceTypeResponse;
  UpdatePermissionOnTarget: Types.UpdatePermissionOnTargetResponse;

  // ==== TAG ====
  CreateTag: Types.Tag;
  DeleteTag: Types.Tag;
  RenameTag: Types.Tag;
  UpdateTagColor: Types.Tag;

  // ==== VARIABLE ====
  CreateVariable: Types.CreateVariableResponse;
  UpdateVariableValue: Types.UpdateVariableValueResponse;
  UpdateVariableDescription: Types.UpdateVariableDescriptionResponse;
  UpdateVariableIsSecret: Types.UpdateVariableIsSecretResponse;
  DeleteVariable: Types.DeleteVariableResponse;

  // ==== ALERT ====
  CloseAlert: Types.NoData;

  // ==== SETTINGS ====
  UpdateDiskLimits: Types.MonitorSettings;
  UpdateJob: Types.MonitorSettings;
};

export type ExecuteResponses = {
  // ==== ALERTER ====
  TestAlerter: Types.Update;
  SendAlert: Types.Update;

  // ==== SERVER ====
  StartContainer: Types.Update;
  RestartContainer: Types.Update;
  PauseContainer: Types.Update;
  UnpauseContainer: Types.Update;
  StopContainer: Types.Update;
  DestroyContainer: Types.Update;
  StartAllContainers: Types.Update;
  RestartAllContainers: Types.Update;
  PauseAllContainers: Types.Update;
  UnpauseAllContainers: Types.Update;
  StopAllContainers: Types.Update;
  PruneContainers: Types.Update;
  DeleteNetwork: Types.Update;
  PruneNetworks: Types.Update;
  DeleteImage: Types.Update;
  PruneImages: Types.Update;
  DeleteVolume: Types.Update;
  PruneVolumes: Types.Update;
  PruneDockerBuilders: Types.Update;
  PruneBuildx: Types.Update;
  PruneSystem: Types.Update;

  // ==== DISK ====
  ScanDisk: Types.Update;
  CleanDisk: Types.Update;

  // ==== MAINTENANCE ====
  BackupCoreDatabase: Types.Update;
  RotateAllServerKeys: Types.Update;
  RotateCoreKeys: Types.Update;
};
