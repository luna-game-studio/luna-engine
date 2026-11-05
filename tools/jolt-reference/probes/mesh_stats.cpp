// Mesh and height field memory: bytes, triangles and sub shape id bits of packed grids.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Physics/Collision/Shape/MeshShape.h>
#include <Jolt/Physics/Collision/Shape/HeightFieldShape.h>
#include <cstdio>
using namespace JPH;
static void grid(int n, float s) {
	TriangleList triangles;
	for (int z = 0; z < n; ++z)
		for (int x = 0; x < n; ++x) {
			float fx = s * x - s * n / 2, fz = s * z - s * n / 2;
			triangles.push_back(Triangle(Vec3(fx, 0, fz), Vec3(fx, 0, fz + s), Vec3(fx + s, 0, fz + s)));
			triangles.push_back(Triangle(Vec3(fx, 0, fz), Vec3(fx + s, 0, fz + s), Vec3(fx + s, 0, fz)));
		}
	MeshShapeSettings settings(triangles);
	Ref<Shape> shape = settings.Create().Get();
	Shape::Stats st = shape->GetStats();
	printf("grid %d: tris %u bytes %zu sizeof(MeshShape) %zu tree %zu per_tri %f bits %u\n", n, st.mNumTriangles, st.mSizeBytes, sizeof(MeshShape), st.mSizeBytes - sizeof(MeshShape), double(st.mSizeBytes) / st.mNumTriangles, shape->GetSubShapeIDBitsRecursive());
}
static void hf(uint n, uint bs, uint bits) {
	HeightFieldShapeSettings settings;
	settings.mSampleCount = n; settings.mBlockSize = bs; settings.mBitsPerSample = bits;
	settings.mHeightSamples.resize(n * n);
	for (uint y = 0; y < n; ++y) for (uint x = 0; x < n; ++x) settings.mHeightSamples[y * n + x] = sinf(0.3f * x) * cosf(0.25f * y);
	Ref<Shape> shape = settings.Create().Get();
	Shape::Stats st = shape->GetStats();
	printf("hf %u bs %u bits %u: tris %u bytes %zu sizeof %zu per_tri %f\n", n, bs, bits, st.mNumTriangles, st.mSizeBytes, sizeof(HeightFieldShape), double(st.mSizeBytes) / st.mNumTriangles);
}
int main() {
	RegisterDefaultAllocator();
	Factory::sInstance = new Factory();
	RegisterTypes();
	grid(2, 1.0f); grid(10, 0.1f); grid(100, 1.0f); hf(1024, 2, 8); hf(1024, 4, 8); hf(33, 2, 16);
	return 0;
}
