// Jolt hair on its CPU compute backend: reference positions for luna-physics-hair's comparison tests.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/ConvexHullShape.h>
#include <Jolt/Physics/Hair/Hair.h>
#include <Jolt/Physics/Hair/HairShaders.h>
#include <Jolt/Compute/CPU/ComputeSystemCPU.h>
#include <Jolt/Shaders/HairWrapper.h>
#include <cstdio>
#include <cmath>
#include <cstring>
#include <cstdlib>
using namespace JPH;
namespace L { static constexpr ObjectLayer NON_MOVING = 0, MOVING = 1; }
class OLP : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a == L::MOVING || b == L::MOVING; } };
class BPL : public BroadPhaseLayerInterface { public: uint GetNumBroadPhaseLayers() const override { return 2; } BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer l) const override { return BroadPhaseLayer((uint8)l); }
#if defined(JPH_EXTERNAL_PROFILE) || defined(JPH_PROFILE_ENABLED)
const char *GetBroadPhaseLayerName(BroadPhaseLayer) const override { return ""; }
#endif
};
class OVB : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a == L::MOVING || b.GetValue() == 1; } };

using SVertex = HairSettings::SVertex;
using SStrand = HairSettings::SStrand;
using Material = HairSettings::Material;
using Gradient = HairSettings::Gradient;

static Material soft()
{
	Material m;
	m.mSimulationStrandsFraction = 1.0f;
	m.mGlobalPose = Gradient(0, 0);
	m.mGravityFactor = Gradient(1, 1);
	m.mBendCompliance = 1.0e-4f;
	return m;
}

static void add_strand(Array<SVertex> &v, Array<SStrand> &s, Vec3 root, Vec3 delta, uint n, uint32 mat = 0)
{
	uint32 start = uint32(v.size());
	for (uint i = 0; i < n; ++i) { Float3 p; (root + float(i) * delta).StoreFloat3(&p); v.push_back(SVertex(p, i == 0 ? 0.0f : 1.0f)); }
	s.push_back(SStrand(start, start + n, mat));
}

static void dump(const char *name, Hair &hair, const HairSettings &s)
{
	for (const SStrand &st : s.mSimStrands)
	{
		float sag = 0, len = 0, rest = 0;
		for (uint i = st.mStartVtx; i < st.mEndVtx; ++i)
		{
			Vec3 p(hair.GetPositions()[i]), m(s.mSimVertices[i].mPosition);
			sag += (p - m).Length();
			if (i > st.mStartVtx) { len += (p - Vec3(hair.GetPositions()[i - 1])).Length(); rest += (m - Vec3(s.mSimVertices[i - 1].mPosition)).Length(); }
		}
		printf("%s material %u: sag %g stretch %g\n", name, st.mMaterialIndex, sag / (st.mEndVtx - st.mStartVtx), len / rest);
	}
}

int main()
{
	RegisterDefaultAllocator();
	Factory::sInstance = new Factory();
	RegisterTypes();
	ComputeSystemResult cs = CreateComputeSystemCPU();
	HairRegisterShaders(StaticCast<ComputeSystemCPU>(cs.Get()));
	ComputeSystem *system = cs.Get();
	Ref<ComputeQueue> queue = system->CreateComputeQueue().Get();
	HairShaders shaders; shaders.Init(system);

	BPL bpl; OVB ovb; OLP olp;
	auto run = [&](const char *name, Array<SVertex> v, Array<SStrand> st, Array<Material> mats, float padding, bool floor, bool rotate, int frames) {
		PhysicsSystem ps; ps.Init(64, 0, 1024, 1024, bpl, ovb, olp);
		if (floor)
		{
			ConvexHullShapeSettings hull;
			for (float x : { -0.5f, 0.5f }) for (float y : { -0.05f, 0.05f }) for (float z : { -0.5f, 0.5f }) hull.mPoints.push_back(Vec3(x, y, z));
			BodyCreationSettings bcs(hull.Create().Get(), RVec3(0.5f, -0.1f, 0), Quat::sIdentity(), EMotionType::Static, L::NON_MOVING);
			ps.GetBodyInterface().CreateAndAddBody(bcs, EActivation::DontActivate);
		}
		Ref<HairSettings> s = new HairSettings;
		s->mMaterials = mats;
		s->mSimulationBoundsPadding = Vec3::sReplicate(padding);
		s->InitRenderAndSimulationStrands(v, st);
		float d; s->Init(d);
		s->InitCompute(system);
		Hair hair(s, RVec3::sZero(), Quat::sIdentity(), L::MOVING);
		hair.Init(system);
		hair.Update(0.0f, Mat44::sIdentity(), nullptr, ps, shaders, system, queue);
		for (int f = 1; f <= frames; ++f)
		{
			if (rotate)
			{
				hair.SetPosition(RVec3(0.3f * sin(0.1f * f), 0, 0));
				hair.SetRotation(Quat::sRotation(Vec3::sAxisY(), 0.05f * f));
			}
			hair.Update(1.0f / 60.0f, Mat44::sIdentity(), nullptr, ps, shaders, system, queue);
		}
		queue->ExecuteAndWait();
		hair.ReadBackGPUState(queue);
		dump(name, hair, *s);
	};

	for (int scene = 0; scene < 2; ++scene)
	{
		Array<SVertex> v; Array<SStrand> st;
		const int N = 128;
		for (int j = 0; j < 2; ++j) for (int i = 0; i < N; ++i)
		{
			float f = float(i) / (N - 1);
			Float3 p;
			if (scene == 0) p = Float3((j == 0? -0.1f : 0.1f) + (i & 1? 0.05f : -0.05f), (1 - f) * 0.5f, 0);
			else { float a = 10 * 2 * JPH_PI * f; p = Float3((j == 0? -0.1f : 0.1f) + 0.05f * Sin(a), (1 - f) * 0.5f, 0.05f * Cos(a)); }
			v.push_back(SVertex(p, i == 0? 0.0f : 1.0f));
		}
		st = { SStrand(0, N, 0), SStrand(N, 2 * N, 1) };
		Material m; m.mGlobalPose = Gradient(0, 0); m.mEnableLRA = false; m.mBendCompliance = 1e-8f; m.mStretchCompliance = 1e-10f;
		m.mBendComplianceMultiplier = { 1, 100, 100, 1 }; m.mGridVelocityFactor = { 0, 0 }; m.mGravityPreloadFactor = 0; m.mGravityFactor = { 1, 0.5f, 0.2f, 0.8f }; m.mSimulationStrandsFraction = 1;
		Material m2 = m; m2.mGravityPreloadFactor = 1;
		run(scene == 0? "zigzag" : "helix", v, st, { m, m2 }, 1.0f, false, false, 120);
	}
	return 0;
}
