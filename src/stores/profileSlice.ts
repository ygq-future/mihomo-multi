import type { StateCreator } from 'zustand'
import * as api from '../services/tauri'
import type {
  AutoUpdateEventPayload,
  AutoUpdaterStatus,
  ProfileItem,
  ProxyNode,
} from '../types'

export interface ProfileSlice {
  profiles: ProfileItem[]
  selectedProfileId: string | null
  profileNodes: Record<string, ProxyNode[]>
  profileLoading: boolean
  updatingProfileIds: Record<string, boolean>
  autoUpdaterStatus: AutoUpdaterStatus | null
  isCheckingAutoUpdates: boolean

  fetchProfiles: () => Promise<void>
  addRemoteProfile: (
    name: string,
    url: string,
    intervalMins: number,
    userAgent?: string | null,
  ) => Promise<ProfileItem>
  addLocalProfile: (name: string, filePath: string) => Promise<ProfileItem>
  updateProfile: (id: string) => Promise<ProfileItem>
  editProfile: (
    id: string,
    name: string,
    url: string | undefined,
    intervalMins: number,
    userAgent?: string | null,
  ) => Promise<ProfileItem>
  setProfileEnabled: (id: string, enabled: boolean) => Promise<ProfileItem>
  deleteProfile: (id: string) => Promise<void>
  fetchProfileNodes: (profileId: string) => Promise<ProxyNode[]>
  setSelectedProfileId: (id: string | null) => void
  openAppDataDir: () => Promise<void>
  openFileInFolder: (filePath: string) => Promise<void>
  fetchAutoUpdaterStatus: () => Promise<void>
  triggerAutoUpdateCheck: () => Promise<AutoUpdateEventPayload[]>
}

export const createProfileSlice: StateCreator<
  ProfileSlice,
  [],
  [],
  ProfileSlice
> = (set, get) => ({
  profiles: [],
  selectedProfileId: null,
  profileNodes: {},
  profileLoading: false,
  updatingProfileIds: {},
  autoUpdaterStatus: null,
  isCheckingAutoUpdates: false,

  fetchProfiles: async () => {
    set({ profileLoading: true })
    try {
      const profiles = await api.getProfiles()
      set({ profiles, profileLoading: false })
    } catch {
      set({ profileLoading: false })
    }
  },

  fetchAutoUpdaterStatus: async () => {
    try {
      const status = await api.getAutoUpdaterStatus()
      set({ autoUpdaterStatus: status })
    } catch {
      // Ignored
    }
  },

  triggerAutoUpdateCheck: async () => {
    set({ isCheckingAutoUpdates: true })
    try {
      const results = await api.triggerAutoUpdateCheck()
      await get().fetchProfiles()
      await get().fetchAutoUpdaterStatus()
      set({ isCheckingAutoUpdates: false })
      return results
    } catch (err) {
      set({ isCheckingAutoUpdates: false })
      throw err
    }
  },

  addRemoteProfile: async (name, url, intervalMins, userAgent) => {
    set({ profileLoading: true })
    try {
      const item = await api.addRemoteProfile(
        name,
        url,
        intervalMins,
        userAgent,
      )
      set((state) => ({
        profiles: [...state.profiles, item],
        profileLoading: false,
      }))
      return item
    } catch (err) {
      set({ profileLoading: false })
      throw err
    }
  },

  addLocalProfile: async (name, filePath) => {
    set({ profileLoading: true })
    try {
      const item = await api.addLocalProfile(name, filePath)
      set((state) => ({
        profiles: [...state.profiles, item],
        profileLoading: false,
      }))
      return item
    } catch (err) {
      set({ profileLoading: false })
      throw err
    }
  },

  updateProfile: async (id) => {
    set((state) => ({
      updatingProfileIds: { ...state.updatingProfileIds, [id]: true },
    }))
    try {
      const updated = await api.updateProfile(id)
      set((state) => ({
        profiles: state.profiles.map((p) => (p.id === id ? updated : p)),
        updatingProfileIds: { ...state.updatingProfileIds, [id]: false },
      }))
      // Invalidate cached nodes
      get()
        .fetchProfileNodes(id)
        .catch(() => {})
      const store = get()
      if (
        'clearEgressCache' in store &&
        typeof store.clearEgressCache === 'function'
      ) {
        store.clearEgressCache(id)
      }
      return updated
    } catch (err) {
      set((state) => ({
        updatingProfileIds: { ...state.updatingProfileIds, [id]: false },
      }))
      throw err
    }
  },

  editProfile: async (id, name, url, intervalMins, userAgent) => {
    set({ profileLoading: true })
    try {
      const updated = await api.editProfile(
        id,
        name,
        url,
        intervalMins,
        userAgent,
      )
      set((state) => {
        const cachedNodes = state.profileNodes[id]
        return {
          profiles: state.profiles.map((p) => (p.id === id ? updated : p)),
          profileNodes: cachedNodes
            ? {
                ...state.profileNodes,
                [id]: cachedNodes.map((node) => ({
                  ...node,
                  profileName: updated.name,
                  runtimeName: `[${updated.name}] ${node.name}`,
                })),
              }
            : state.profileNodes,
          profileLoading: false,
        }
      })
      return updated
    } catch (err) {
      set({ profileLoading: false })
      throw err
    }
  },

  setProfileEnabled: async (id, enabled) => {
    const updated = await api.setProfileEnabled(id, enabled)
    set((state) => ({
      profiles: state.profiles.map((p) => (p.id === id ? updated : p)),
    }))
    return updated
  },

  deleteProfile: async (id) => {
    set({ profileLoading: true })
    try {
      await api.deleteProfile(id)
      set((state) => {
        const nextNodes = { ...state.profileNodes }
        delete nextNodes[id]
        return {
          profiles: state.profiles.filter((p) => p.id !== id),
          selectedProfileId:
            state.selectedProfileId === id ? null : state.selectedProfileId,
          profileNodes: nextNodes,
          profileLoading: false,
        }
      })
    } catch (err) {
      set({ profileLoading: false })
      throw err
    }
  },

  fetchProfileNodes: async (profileId) => {
    const nodes = await api.getProfileNodes(profileId)
    set((state) => ({
      profileNodes: {
        ...state.profileNodes,
        [profileId]: nodes,
      },
    }))
    return nodes
  },

  setSelectedProfileId: (selectedProfileId) => set({ selectedProfileId }),

  openAppDataDir: async () => {
    await api.openAppDataDir()
  },

  openFileInFolder: async (filePath) => {
    await api.openFileInFolder(filePath)
  },
})
