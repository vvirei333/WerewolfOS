/*
 * Host-side Vulkan probe for the GSI software-rendering bring-up.
 *
 * Runs under qemu-aarch64-static with the GSI/Android Bionic sysroot and the
 * Termux SwiftShader ICD (VK_ICD_FILENAMES=.../vk_swiftshader_icd.json). It
 * reports instance extensions (whether VK_KHR_android_surface exists) and
 * tries VK_EXT_headless_surface, including surface queue support and formats.
 *
 * Build with the NDK clang and a Vulkan header tree:
 *   $CC -I/path/to/vulkan-headers -fPIE -pie -Wl,-z,max-page-size=4096 \
 *       -o /tmp/vkheadlessprobe vkheadlessprobe.c
 */
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <vulkan/vulkan.h>

typedef VkResult (VKAPI_PTR *PFN_vkCreateAndroidSurfaceKHR)(
    VkInstance, const void *, const VkAllocationCallbacks *, VkSurfaceKHR *);

static PFN_vkGetInstanceProcAddr gipa;

int main(void) {
    void *h = dlopen("libvulkan.so", RTLD_NOW);
    if (!h) {
        printf("dlopen libvulkan.so failed: %s\n", dlerror());
        return 2;
    }
    gipa = (PFN_vkGetInstanceProcAddr)dlsym(h, "vkGetInstanceProcAddr");
    PFN_vkCreateInstance create =
        (PFN_vkCreateInstance)(gipa ? gipa(NULL, "vkCreateInstance") : NULL);
    if (!gipa || !create) {
        printf("vkGetInstanceProcAddr/vkCreateInstance unavailable\n");
        return 3;
    }

    PFN_vkEnumerateInstanceExtensionProperties enum_ext =
        (PFN_vkEnumerateInstanceExtensionProperties)dlsym(
            h, "vkEnumerateInstanceExtensionProperties");
    if (enum_ext) {
        uint32_t n = 0;
        if (enum_ext(NULL, &n, NULL) == VK_SUCCESS && n > 0 && n <= 256) {
            VkExtensionProperties exts[256];
            if (enum_ext(NULL, &n, exts) == VK_SUCCESS) {
                printf("instance extensions=%u\n", n);
                int android = 0;
                for (uint32_t i = 0; i < n; i++) {
                    if (strcmp(exts[i].extensionName, "VK_KHR_android_surface") == 0)
                        android = 1;
                    if (strstr(exts[i].extensionName, "surface") ||
                        strstr(exts[i].extensionName, "android") ||
                        strstr(exts[i].extensionName, "swapchain"))
                        printf("  ext %s\n", exts[i].extensionName);
                }
                printf("has_VK_KHR_android_surface=%d\n", android);
            }
        }
    }

    const char *exts[] = {"VK_KHR_surface", "VK_EXT_headless_surface"};
    VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO};
    app.pApplicationName = "vkheadlessprobe";
    app.apiVersion = VK_API_VERSION_1_1;
    VkInstanceCreateInfo ici = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    ici.pApplicationInfo = &app;
    ici.enabledExtensionCount = 2;
    ici.ppEnabledExtensionNames = exts;
    VkInstance inst = VK_NULL_HANDLE;
    VkResult r = create(&ici, NULL, &inst);
    printf("vkCreateInstance=%d\n", r);
    if (r != VK_SUCCESS) return 4;

    PFN_vkEnumeratePhysicalDevices enum_pd =
        (PFN_vkEnumeratePhysicalDevices)gipa(inst, "vkEnumeratePhysicalDevices");
    uint32_t n = 0;
    r = enum_pd(inst, &n, NULL);
    printf("physical devices=%u rc=%d\n", n, r);
    if (r != VK_SUCCESS || n == 0) return 5;
    VkPhysicalDevice pd;
    enum_pd(inst, &n, &pd);

    PFN_vkGetPhysicalDeviceQueueFamilyProperties qp =
        (PFN_vkGetPhysicalDeviceQueueFamilyProperties)gipa(
            inst, "vkGetPhysicalDeviceQueueFamilyProperties");
    uint32_t qn = 0;
    qp(pd, &qn, NULL);
    VkQueueFamilyProperties qprops[8];
    if (qn > 8) qn = 8;
    qp(pd, &qn, qprops);
    uint32_t qf = 0;
    for (uint32_t i = 0; i < qn; i++) {
        if (qprops[i].queueFlags & VK_QUEUE_GRAPHICS_BIT) {
            qf = i;
            break;
        }
    }
    printf("queue family=%u flags=0x%x\n", qf, qprops[qf].queueFlags);

    PFN_vkCreateHeadlessSurfaceEXT headless =
        (PFN_vkCreateHeadlessSurfaceEXT)gipa(inst, "vkCreateHeadlessSurfaceEXT");
    PFN_vkCreateAndroidSurfaceKHR android_fn =
        (PFN_vkCreateAndroidSurfaceKHR)gipa(inst, "vkCreateAndroidSurfaceKHR");
    printf("vkCreateHeadlessSurfaceEXT=%p vkCreateAndroidSurfaceKHR=%p\n",
           (void *)headless, (void *)android_fn);

    if (headless) {
        VkHeadlessSurfaceCreateInfoEXT hci = {
            VK_STRUCTURE_TYPE_HEADLESS_SURFACE_CREATE_INFO_EXT};
        VkSurfaceKHR surf = VK_NULL_HANDLE;
        r = headless(inst, &hci, NULL, &surf);
        printf("vkCreateHeadlessSurfaceEXT=%d\n", r);
        if (r == VK_SUCCESS) {
            PFN_vkGetPhysicalDeviceSurfaceSupportKHR support =
                (PFN_vkGetPhysicalDeviceSurfaceSupportKHR)gipa(
                    inst, "vkGetPhysicalDeviceSurfaceSupportKHR");
            PFN_vkGetPhysicalDeviceSurfaceCapabilitiesKHR caps_fn =
                (PFN_vkGetPhysicalDeviceSurfaceCapabilitiesKHR)gipa(
                    inst, "vkGetPhysicalDeviceSurfaceCapabilitiesKHR");
            VkBool32 supported = 0;
            VkResult sr = support(pd, qf, surf, &supported);
            VkSurfaceCapabilitiesKHR caps;
            memset(&caps, 0, sizeof(caps));
            VkResult cr = caps_fn(pd, surf, &caps);
            printf("headless support rc=%d supported=%u caps rc=%d extent=%ux%u\n",
                   sr, supported, cr, caps.currentExtent.width,
                   caps.currentExtent.height);
        }
    }
    return android_fn ? 0 : 7;
}
