#import <MetalFX/MetalFX.h>
#import <Metal/Metal.h>
#import <Foundation/Foundation.h>

bool of_spatial_available(void) {
    id<MTLDevice> device=MTLCreateSystemDefaultDevice();
    return device && [MTLFXSpatialScalerDescriptor supportsDevice:device];
}

// Owned by one render thread. Release the scaler when a session ends or
// the user changes modes. Only access the borrowed textures during this call.
bool of_spatial(void *src,void *dst) {
    @autoreleasepool {
        static id<MTLFXSpatialScaler> scaler;
        static id<MTLCommandQueue> queue;
        id<MTLTexture> input=(__bridge id<MTLTexture>)src;
        id<MTLTexture> output=(__bridge id<MTLTexture>)dst;
        if(!input || !output) { scaler=nil; queue=nil; return false; }
        if(!scaler || queue.device!=input.device || scaler.inputWidth!=input.width ||
           scaler.inputHeight!=input.height || scaler.outputWidth!=output.width || scaler.outputHeight!=output.height) {
            MTLFXSpatialScalerDescriptor *d=[MTLFXSpatialScalerDescriptor new];
            d.inputWidth=input.width; d.inputHeight=input.height;
            d.outputWidth=output.width; d.outputHeight=output.height;
            d.colorTextureFormat=input.pixelFormat; d.outputTextureFormat=output.pixelFormat;
            d.colorProcessingMode=MTLFXSpatialScalerColorProcessingModePerceptual;
            scaler=[d newSpatialScalerWithDevice:input.device];
            queue=[input.device newCommandQueue];
            if(!queue || !scaler || (input.usage & scaler.colorTextureUsage)!=scaler.colorTextureUsage ||
               (output.usage & scaler.outputTextureUsage)!=scaler.outputTextureUsage) {
                fprintf(stderr,"MetalFX texture requirements unavailable\n");
                scaler=nil; return false;
            }
            fprintf(stderr,"MetalFX %lux%lu -> %lux%lu\n",(unsigned long)input.width,(unsigned long)input.height,
                    (unsigned long)output.width,(unsigned long)output.height);
        }
        id<MTLCommandBuffer> cmd=[queue commandBuffer];
        if(!cmd) return false;
        scaler.colorTexture=input; scaler.outputTexture=output;
        [scaler encodeToCommandBuffer:cmd];
        [cmd commit]; [cmd waitUntilCompleted];
        scaler.colorTexture=nil; scaler.outputTexture=nil;
        return cmd.status==MTLCommandBufferStatusCompleted;
    }
}
