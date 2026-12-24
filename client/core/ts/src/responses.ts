import * as Types from "./types.js";

export type ReadResponses = {
  GetVersion: Types.GetVersionResponse;
  GetCoreInfo: Types.GetCoreInfoResponse;

  // ==== SERVER ====
  GetServer: Types.GetServerResponse;
  GetServerActionState: Types.GetServerActionStateResponse;
  ListServers: Types.ListServersResponse;

  // ==== DOCKER ====
  ListAllContainers: Types.ListAllContainersResponse;
  ListContainers: Types.ListContainersResponse;
  InspectContainer: Types.InspectContainerResponse;
  GetContainerLog: Types.GetContainerLogResponse;
  SearchContainerLog: Types.SearchContainerLogResponse;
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
  ListAlerters: Types.ListAlertersResponse;
  ListFullAlerters: Types.ListFullAlertersResponse;

  // ==== USER ====
  GetUsername: Types.GetUsernameResponse;
  ListLoginRecords: Types.ListLoginRecordsResponse;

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
};

export type WriteResponses = {
  // ==== RESOURCE ====
  UpdateResourceMeta: Types.UpdateResourceMetaResponse;

  // ==== SERVER ====
  DeleteServer: Types.Server;
  UpdateServer: Types.Server;
  RenameServer: Types.Update;
  UpdateServerPublicKey: Types.Update;
  RotateServerKeys: Types.Update;

  // ==== ALERTER ====
  CreateAlerter: Types.Alerter;
  DeleteAlerter: Types.Alerter;
  UpdateAlerter: Types.Alerter;
  RenameAlerter: Types.Update;

  // ==== ONBOARDING KEY ====
  CreateOnboardingKey: Types.CreateOnboardingKeyResponse;

  // ==== USER ====
  PushRecentlyViewed: Types.PushRecentlyViewedResponse;
  SetLastSeenUpdate: Types.SetLastSeenUpdateResponse;
  EndUserSessions: Types.EndUserSessionsResponse;

  // ==== ALERT ====
  CloseAlert: Types.NoData;

  // ==== SETTINGS ====
  UpdateDiskLimits: Types.MonitorSettings;
  UpdateAlertSwitch: Types.MonitorSettings;
  UpdateJob: Types.MonitorSettings;
};

export type ExecuteResponses = {
  // ==== ALERTER ====
  TestAlerter: Types.Update;

  // ==== DISK ====
  ScanDisk: Types.Update;
  CleanDisk: Types.Update;

  // ==== MAINTENANCE ====
  BackupCoreDatabase: Types.Update;
  RotateAllServerKeys: Types.Update;
  RotateCoreKeys: Types.Update;
};
